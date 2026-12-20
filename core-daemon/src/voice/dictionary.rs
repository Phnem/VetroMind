//! Host-local vocabulary. See NOTICE.md for the source of the topical packs.
use crate::db::Database;
use anyhow::{ensure, Result};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::LazyLock,
};

type Catalog = BTreeMap<String, Vec<String>>;
pub static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(include_str!("terms.json")).expect("bundled vocabulary"));

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub packs: Vec<String>,
    pub entries: Vec<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            packs: vec!["vetro".into()],
            entries: vec![],
        }
    }
}

const MAX_ENTRIES: usize = 1000;
const PROMPT_BYTES: usize = 200;
fn valid(term: &str) -> bool {
    !term.is_empty()
        && term.chars().count() <= 80
        && term.chars().any(char::is_alphanumeric)
        && !term
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | '=' | ',' | '→'))
}

fn parts(entry: &str) -> (&str, &str) {
    entry
        .split_once("=>")
        .or_else(|| entry.split_once('→'))
        .map(|(a, b)| (a.trim(), b.trim()))
        .unwrap_or((entry.trim(), entry.trim()))
}

impl Settings {
    pub fn read(db: &Database) -> Result<Self> {
        db.with_conn(|conn| {
            let value: Option<String> = conn
                .query_row(
                    "SELECT value_json FROM kv_settings WHERE key='voice_dictionary'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            match value {
                Some(s) => Ok(serde_json::from_str(&s)?),
                None => Ok(Self::default()),
            }
        })
    }
    pub fn save(&self, db: &Database) -> Result<()> {
        let mut seen = HashSet::new();
        ensure!(
            self.packs
                .iter()
                .all(|id| CATALOG.contains_key(id) && seen.insert(id)),
            "Unknown or duplicate dictionary pack"
        );
        ensure!(
            self.entries.len() <= MAX_ENTRIES,
            "Too many dictionary entries"
        );
        let mut keys = HashSet::new();
        for (i, item) in self.entries.iter().enumerate() {
            let (source, target) = parts(item);
            ensure!(
                valid(source) && valid(target) && keys.insert(source.to_lowercase()),
                "Invalid or duplicate dictionary entry at line {}",
                i + 1
            );
        }
        let json = serde_json::to_string(self)?;
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO kv_settings(key,value_json) VALUES ('voice_dictionary',?1)
            ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",
                [json],
            )?;
            Ok(())
        })
    }
}

// Pronunciations are enabled only with their canonical term. No regex or executable substitutions.
const ALIASES: &[(&str, &[&str])] = &[
    (
        "Vetro Mind",
        &[
            "ветро майнд",
            "ветро майн",
            "ветромайнд",
            "vetro mind",
            "vetro mine",
        ],
    ),
    ("Vetro Studio", &["ветро студио", "ветро студия"]),
    ("Vetro Collection", &["ветро коллекшн", "ветро коллекшен"]),
    ("Kotlin", &["котлин"]),
    (
        "Cloudflare Workers",
        &[
            "клаудфлер воркерс",
            "клаудфлэр воркерс",
            "cloud flare workers",
        ],
    ),
    ("VRAM", &["ви рам", "вирам"]),
    ("API", &["эй пи ай", "эйпиай"]),
    ("GGUF", &["джи джи ю эф", "джи джи у эф"]),
    ("MCP", &["эм си пи", "эмсипи"]),
    ("Whisper", &["виспер", "уиспер"]),
    ("Claude Code", &["клод код", "клоуд код"]),
    (
        "Hugging Face",
        &["хаггинг фейс", "хагинг фейс", "huggingface"],
    ),
    ("OpenRouter", &["опен роутер", "опенроутер", "open router"]),
    ("ChatGPT", &["чат джи пи ти", "чатджипити", "chat gpt"]),
    ("OpenAI", &["опен эй ай", "open ai"]),
    ("llama.cpp", &["лама си плюс плюс", "llama cpp"]),
    ("CUDA", &["кьюда"]),
    ("Qwen", &["квен"]),
    ("ComfyUI", &["комфи ю ай", "comfy ui"]),
    ("Jetpack Compose", &["джетпак компоуз", "джет пак компоуз"]),
    ("SwiftUI", &["свифт ю ай", "swift ui"]),
    ("Flutter", &["флаттер"]),
    ("React Native", &["реакт нейтив"]),
    ("TypeScript", &["тайпскрипт", "тайп скрипт", "type script"]),
    (
        "JavaScript",
        &["джаваскрипт", "джава скрипт", "java script"],
    ),
    ("Node.js", &["ноуд джи эс", "node js"]),
    ("Next.js", &["некст джи эс", "next js"]),
    ("WebSocket", &["вебсокет", "веб сокет"]),
    ("Figma", &["фигма"]),
    ("Docker", &["докер"]),
    ("Kubernetes", &["кубернетес", "кубернетис"]),
    (
        "PostgreSQL",
        &["постгрес", "постгрес кью эль", "postgres sql"],
    ),
    ("MySQL", &["май эскьюэль", "my sequel"]),
    ("SQLite", &["эс кью лайт", "сикулайт"]),
    ("PyTorch", &["пайторч", "пай торч"]),
    ("C#", &["си шарп", "c sharp"]),
    (".NET", &["дотнет", "дот нет", "dot net"]),
];

struct Rule {
    key: String,
    target: String,
    alias: bool,
}
pub struct Dictionary {
    pub prompt: String,
    // Bucketing by first character keeps a long user dictionary cheap to scan.
    rules: HashMap<char, Vec<Rule>>,
}

impl Dictionary {
    pub fn new(settings: &Settings) -> Self {
        let mut dict = Self {
            prompt: String::new(),
            rules: HashMap::new(),
        };
        let mut seen = HashSet::new();
        let mut terms = Vec::<&str>::new();
        let mut remember = |term| {
            if seen.insert(term) {
                terms.push(term);
            }
        };
        for item in &settings.entries {
            let (key, term) = parts(item);
            remember(term);
            dict.add(key, term);
        }
        // Interleave packs so multiple enabled topics share the short Whisper hint.
        let packs: Vec<_> = settings
            .packs
            .iter()
            .filter_map(|id| CATALOG.get(id))
            .collect();
        for i in 0..packs.iter().map(|p| p.len()).max().unwrap_or(0) {
            for pack in &packs {
                if let Some(term) = pack.get(i) {
                    remember(term.as_str());
                }
            }
        }
        for term in terms {
            if dict.prompt.len() + term.len() + 3 <= PROMPT_BYTES {
                if !dict.prompt.is_empty() {
                    dict.prompt.push_str(", ");
                }
                dict.prompt.push_str(term);
            }
            // These are also everyday words. Bias recognition without recasing ordinary sentences.
            if !matches!(
                term,
                "REST"
                    | "Room"
                    | "React"
                    | "Swift"
                    | "Sketch"
                    | "Delay"
                    | "Mixing"
                    | "Chorus"
                    | "Unity"
                    | "Unreal"
                    | "Expo"
                    | "Bun"
                    | "Express"
                    | "Vulkan"
                    | "Whisper"
                    | "Rust"
                    | "Portfolio"
                    | "Mastering"
                    | "Limiter"
                    | "RAG"
                    | "SOC"
                    | "Helm"
                    | "Firewall"
                    | "Vite"
                    | "Drizzle"
            ) {
                dict.add(term, term);
            }
            if let Some((_, aliases)) = ALIASES.iter().find(|(t, _)| *t == term) {
                for alias in *aliases {
                    dict.add(alias, term);
                }
            }
        }
        if !dict.prompt.is_empty() {
            dict.prompt.push('.');
        }
        for rules in dict.rules.values_mut() {
            rules.sort_by_key(|r| std::cmp::Reverse(r.key.len()));
        }
        dict
    }

    fn add(&mut self, key: &str, target: &str) {
        let key = key.to_lowercase();
        let Some(first) = key.chars().next() else {
            return;
        };
        let rules = self.rules.entry(first).or_default();
        if !rules.iter().any(|r| r.key == key) {
            rules.push(Rule {
                alias: key != target.to_lowercase(),
                key,
                target: target.into(),
            });
        }
    }

    pub fn is_echo(&self, text: &str) -> bool {
        let normalize = |s: &str| s.trim().trim_end_matches(['.', ',', '!']).to_lowercase();
        self.prompt.matches(", ").count() >= 2 && normalize(&self.prompt) == normalize(text)
    }

    // One pass, longest whole term first. Never rewrite word fragments or code identifiers.
    pub fn apply(&self, text: &str, aliases: bool) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        let boundary = |c: char| !c.is_alphanumeric() && c != '_';
        while let Some(ch) = rest.chars().next() {
            let offset = text.len() - rest.len();
            let prefix = &text[..offset];
            if prefix.chars().next_back().is_none_or(boundary) {
                let first = ch.to_lowercase().next().unwrap();
                if let Some(rules) = self.rules.get(&first) {
                    let mut found = false;
                    for r in rules {
                        if !aliases && r.alias {
                            continue;
                        }
                        // Compare by characters, since Unicode case changes need not preserve byte length.
                        let mut iter = rest.chars();
                        if !r
                            .key
                            .chars()
                            .all(|k| iter.next().is_some_and(|c| c.to_lowercase().eq([k])))
                        {
                            continue;
                        }
                        let tail = iter.as_str();
                        if !tail.chars().next().is_none_or(boundary) {
                            continue;
                        }
                        out.push_str(&r.target);
                        rest = tail;
                        found = true;
                        break;
                    }
                    if found {
                        continue;
                    }
                }
            }
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persistent_and_opt_in() {
        let db = Database::in_memory().unwrap();
        let mut s = Settings::read(&db).unwrap();
        let d = Dictionary::new(&s);
        assert_eq!(
            d.apply("ветро майнд, котлин и докер", true),
            "Vetro Mind, Kotlin и докер"
        );
        s.packs.push("devops".into());
        s.entries = vec![
            "Тестовый проект => Vetro Lab".into(),
            "ветро майнд => VM".into(),
        ];
        s.save(&db).unwrap();
        assert_eq!(s, Settings::read(&db).unwrap());
        let d = Dictionary::new(&s);
        assert!(d.prompt.starts_with("Vetro Lab, VM, "));
        assert_eq!(d.apply("Ветро Майнд, докер!", true), "VM, Docker!");
        assert_eq!(d.apply("тестовый проект", false), "тестовый проект");
        s.entries.push("ТЕСТОВЫЙ ПРОЕКТ".into());
        assert!(s.save(&db).is_err());
        assert_eq!(Settings::read(&db).unwrap().entries.len(), 2);
    }

    #[test]
    fn whole_terms_non_cascading_and_longest_first() {
        let d = Dictionary::new(&Settings {
            packs: vec!["web-dev".into()],
            entries: vec![
                "кот => пёс".into(),
                "кот в сапогах => Puss in Boots".into(),
                "пёс => собака".into(),
            ],
        });
        assert_eq!(
            d.apply("Кот в сапогах, кот, котик и кот_id", true),
            "Puss in Boots, пёс, котик и кот_id"
        );
        assert_eq!(
            d.apply("next.js, node js, react to this.", true),
            "Next.js, Node.js, react to this."
        );
    }

    #[test]
    fn prompt_is_bounded_and_all_terms_remain_available() {
        let d = Dictionary::new(&Settings {
            packs: CATALOG.keys().cloned().collect(),
            entries: (0..1000).map(|n| format!("MyName{n}")).collect(),
        });
        assert!(d.prompt.len() <= PROMPT_BYTES && d.is_echo(&d.prompt));
        assert!(!d.is_echo("MyName1, MyName2"));
        assert_eq!(
            d.apply("myname999 на дот нет и си шарп", true),
            "MyName999 на .NET и C#"
        );
        let empty = Dictionary::new(&Settings {
            packs: vec![],
            entries: vec![],
        });
        assert!(empty.prompt.is_empty());
        assert_eq!(empty.apply("котлин", true), "котлин");
    }

    #[test]
    fn shipped_terms_are_valid() {
        for (word, _) in ALIASES {
            assert!(CATALOG.values().flatten().any(|s| s == word), "{word}");
        }
        assert!(CATALOG.values().flatten().all(|s| valid(s)));
    }
}
