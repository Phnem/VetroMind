//! Local lexical index built on discovery. No filesystem, transport or model calls.
use super::{McpDiscoveredTool, McpServerRecord};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub struct Catalog {
    server: McpServerRecord,
    pub tools: Vec<McpDiscoveredTool>,
    rows: Vec<Row>,
    postings: HashMap<String, Vec<(usize, u8)>>,
    by_name: HashMap<String, usize>,
}

struct Row {
    length: usize,
    key: String,
    signature: String,
}

#[derive(Clone)]
pub struct Hit {
    pub catalog: Arc<Catalog>,
    pub pos: usize,
    pub score: f32,
    pub strong: bool,
}

impl Hit {
    pub fn tool(&self) -> &McpDiscoveredTool {
        &self.catalog.tools[self.pos]
    }
    pub fn full_name(&self) -> &str {
        &self.catalog.rows[self.pos].key
    }
    pub fn signature(&self) -> &str {
        &self.catalog.rows[self.pos].signature
    }
    pub fn server_id(&self) -> &str {
        &self.catalog.server.id
    }
}

fn canonical(s: &str) -> &str {
    match s {
        "прочитай" | "прочитать" | "посмотри" | "чтение" | "читать" | "read" => {
            "read"
        }
        "файл" | "файла" | "файлов" | "файлы" | "files" => "file",
        "журнал" | "журнала" | "лога" | "лог" | "логи" | "логах" | "логов" | "logs" => {
            "log"
        }
        "ошибка" | "ошибки" | "ошибку" | "ошибок" | "errors" => "error",
        "сборка" | "сборку" | "сборки" | "собери" | "компиляции" | "compile" => {
            "build"
        }
        "найди" | "поиск" | "искать" | "найти" | "find" => "search",
        "браузер" | "браузере" | "браузера" => "browser",
        "скриншот" | "снимок" | "скрин" => "screenshot",
        "экрана" | "экран" | "экране" => "screen",
        "кликни" | "нажми" | "клик" => "click",
        "открой" | "открыть" => "open",
        "скачай" | "скачать" => "download",
        "таблицу" | "таблица" | "таблицы" | "tables" => "table",
        "изображение" | "картинку" | "изображения" | "images" => {
            "image"
        }
        "тесты" | "тестов" | "тест" | "tests" => "test",
        "найденные" | "покажи" | "список" | "show" => "list",
        "issues" | "задачу" | "тикет" => "issue",
        "создай" | "создать" => "create",
        "документация" | "документации" | "документацию" | "documentation" => {
            "docs"
        }
        "питон" | "py" => "python",
        "kt" | "kts" => "kotlin",
        "rs" => "rust",
        _ => s,
    }
}

fn words(s: &str, limit: usize) -> impl Iterator<Item = String> + '_ {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| (2..=80).contains(&s.len()))
        .take(limit)
        .map(|s| canonical(&s.to_lowercase()).to_owned())
        .filter(|s| {
            !matches!(
                s.as_str(),
                "и" | "на"
                    | "от"
                    | "по"
                    | "не"
                    | "для"
                    | "из"
                    | "это"
                    | "the"
                    | "to"
                    | "of"
                    | "in"
                    | "and"
                    | "for"
                    | "with"
                    | "tool"
                    | "mcp"
                    | "string"
                    | "object"
                    | "boolean"
                    | "number"
            )
        })
}

pub fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

impl Catalog {
    pub fn matches(&self, server: &McpServerRecord) -> bool {
        server.enabled && &self.server == server
    }

    pub fn tool(&self, name: &str) -> Option<&McpDiscoveredTool> {
        self.by_name.get(name).and_then(|&i| self.tools.get(i))
    }

    pub fn exact(self: &Arc<Self>, name: &str) -> Option<Hit> {
        let &pos = self.by_name.get(name)?;
        Some(Hit {
            catalog: self.clone(),
            pos,
            score: f32::MAX,
            strong: true,
        })
    }

    pub fn new(server: &McpServerRecord, tools: Vec<McpDiscoveredTool>) -> Self {
        let mut postings: HashMap<String, Vec<(usize, u8)>> = HashMap::new();
        let mut rows = Vec::new();
        let mut by_name = HashMap::new();
        let mut duplicates = HashSet::new();
        let seed = Sha256::new_with_prefix(serde_json::to_vec(server).unwrap());
        for (pos, t) in tools.iter().enumerate() {
            if by_name.insert(t.name.clone(), pos).is_some() {
                duplicates.insert(t.name.clone());
            }
            // Each term counts at most once per field. Untrusted descriptions
            // cannot improve their rank by repeating a keyword.
            let mut terms = HashMap::new();
            let mut add = |text: &str, n, weight| {
                for term in words(text, n) {
                    let entry = terms.entry(term).or_insert(0u8);
                    *entry = (*entry).max(weight);
                }
            };
            add(&t.name, 16, 6);
            add(&server.name, 6, 2);
            if let Some(map) = t.input_schema["properties"].as_object() {
                for (name, arg) in map.iter().take(24) {
                    add(name, 4, 3);
                    if let Some(kind) = arg["format"].as_str().or(arg["type"].as_str()) {
                        add(kind, 2, 1);
                    }
                }
            }
            add(&t.description.chars().take(240).collect::<String>(), 32, 1);
            let key = format!("{}/{}", server.id, t.name);
            let signature = hex::encode(
                seed.clone()
                    .chain_update(serde_json::to_vec(t).unwrap())
                    .finalize(),
            );
            rows.push(Row {
                length: terms.len(),
                key,
                signature,
            });
            for (word, weight) in terms {
                postings.entry(word).or_default().push((pos, weight));
            }
        }
        for name in duplicates {
            by_name.remove(&name);
        }
        Self {
            server: server.clone(),
            tools,
            by_name,
            postings,
            rows,
        }
    }
}

/// BM25 with field boosts. Document frequencies span all currently enabled servers.
pub fn rank(catalogs: &[Arc<Catalog>], query: &str, step: &str, extensions: &[String]) -> Vec<Hit> {
    let n = catalogs.iter().map(|c| c.rows.len()).sum::<usize>();
    if n == 0 {
        return vec![];
    }
    let avg = catalogs
        .iter()
        .flat_map(|c| &c.rows)
        .map(|r| r.length)
        .sum::<usize>() as f32
        / n as f32;
    let mut terms = std::collections::BTreeMap::new();
    for word in words(query, 96) {
        terms.insert(word, 1.0f32);
    }
    for word in words(step, 12) {
        terms.entry(word).or_insert(0.55);
    }
    if terms.is_empty() {
        return vec![];
    }
    for ext in extensions.iter().take(5) {
        terms.entry(canonical(ext).to_owned()).or_insert(0.20);
    }
    let exact: HashSet<_> = query
        .split(|c: char| !c.is_alphanumeric() && !"_./-".contains(c))
        .take(192)
        .collect();
    let mut hits = vec![];
    for cat in catalogs {
        let mut scores = vec![(0f32, false); cat.rows.len()];
        for (term, q) in &terms {
            let Some(matches) = cat.postings.get(term) else {
                continue;
            };
            let df = catalogs
                .iter()
                .filter_map(|c| c.postings.get(term))
                .map(Vec::len)
                .sum::<usize>() as f32;
            let idf = ((n as f32 + 1.0) / (df + 0.5)).ln();
            for &(i, weight) in matches {
                let len = cat.rows[i].length as f32 / avg.max(1.);
                let tf = weight as f32;
                scores[i].0 += q * idf * (2.2 * tf) / (tf + 1.2 * (0.25 + 0.75 * len)) * tf.sqrt();
                if *q >= 0.55 && weight == 6 {
                    scores[i].1 = true;
                }
            }
        }
        for (pos, (mut score, mut strong)) in scores.into_iter().enumerate() {
            let name = &cat.tools[pos].name;
            if !identifier(name) || !identifier(&cat.server.id) || !cat.by_name.contains_key(name) {
                continue;
            }
            if exact.contains(cat.rows[pos].key.as_str()) {
                score += 2000.;
                strong = true;
            } else if exact.contains(name.as_str()) {
                score += 1000.;
                strong = true;
            }
            if score > 0.0 {
                hits.push(Hit {
                    catalog: cat.clone(),
                    pos,
                    score,
                    strong,
                });
            }
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.full_name().cmp(b.full_name()))
    });
    hits.truncate(5);
    hits
}
