//! Per-run MCP selection. Top results live only in the next model request.
use super::{context, tools::ToolOut, Worker};
use crate::mcp::{
    self,
    index::{self, Catalog, Hit},
    McpServerRecord,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub(super) struct Selection {
    prompt: String,
    extensions: Vec<String>,
    step: String,
    loaded: Mutex<Option<String>>,
    pub direct: HashMap<String, Hit>,
}

pub(super) fn servers(w: &Worker) -> Result<Vec<McpServerRecord>, String> {
    if !w.req.agent || !w.st.db.load_settings().is_ok_and(|s| s.module_mcp_enabled) {
        return Err("Менеджер MCP выключен или недоступен".into());
    }
    let list =
        w.st.db
            .with_conn(mcp::list_servers)
            .map_err(|_| "Каталог MCP недоступен")?;
    Ok(list.into_iter().filter(|s| s.enabled).collect())
}

async fn catalogs(w: &Worker, servers: &[McpServerRecord]) -> Vec<Arc<Catalog>> {
    let mut result = vec![];
    for server in servers {
        if let Some(c) = w.st.mcp.cached_catalog(server).await {
            result.push(c)
        }
    }
    result
}

impl Selection {
    pub fn init(&mut self, text: &str, before: &HashMap<String, (u64, u128)>) {
        self.prompt = text.chars().take(4096).collect();
        let mut counts = HashMap::new();
        for path in before.keys() {
            if let Some((_, ext)) = path.rsplit_once('.').filter(|(_, ext)| ext.len() <= 12) {
                *counts.entry(ext.to_ascii_lowercase()).or_insert(0usize) += 1;
            }
        }
        let mut types: Vec<_> = counts.into_iter().collect();
        types.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        self.extensions = types.into_iter().take(5).map(|p| p.0).collect();
    }

    pub fn step(&mut self, name: &str, raw: &str) {
        // Do not use tool output, credentials, shell commands or arbitrary model prose.
        self.step.clear();
        if let Ok(args) = serde_json::from_str::<Value>(raw) {
            for field in ["path", "tool_name", "name"] {
                if let Some(value) = args[field].as_str() {
                    self.step.push(' ');
                    self.step.extend(value.chars().take(128));
                }
            }
        }
        if let Some(hit) = self.direct.get(name) {
            self.step.push_str(&hit.tool().name);
        }
    }

    pub fn rank(&self, index: &[Arc<Catalog>]) -> Vec<Hit> {
        index::rank(index, &self.prompt, &self.step, &self.extensions)
    }
}

// Only project plain schemas. Complex schemas remain available through inspect.
// Never copy arbitrary server descriptions, defaults or instructions into tool definitions.
fn direct_definition(hit: &Hit) -> Option<(String, Value)> {
    let t = hit.tool();
    let schema = &t.input_schema;
    if schema["type"] != "object" {
        return None;
    }
    let fields = schema["properties"].as_object()?;
    if fields.len() > 12 {
        return None;
    }
    let mut properties = serde_json::Map::new();
    for (name, field) in fields {
        if !index::identifier(name) {
            return None;
        }
        let kind = field["type"].as_str()?;
        if !matches!(kind, "string" | "boolean" | "integer" | "number") {
            return None;
        }
        let mut prop = json!({"type":kind});
        if let Some(values) = field.get("enum") {
            if values.as_array()?.len() > 16
                || !values.as_array()?.iter().all(|v| {
                    v.is_number() || v.is_boolean() || v.as_str().is_some_and(index::identifier)
                })
            {
                return None;
            }
            prop["enum"] = values.clone();
        }
        properties.insert(name.clone(), prop);
    }
    let required = schema.get("required").cloned().unwrap_or(json!([]));
    if required
        .as_array()?
        .iter()
        .any(|k| !k.as_str().is_some_and(|s| fields.contains_key(s)))
    {
        return None;
    }
    let stem: String = t
        .name
        .chars()
        .take(40)
        .map(|c| if c == '.' { '_' } else { c })
        .collect();
    let alias = format!("mcp__{stem}_{}", &hit.signature()[..12]);
    let def = json!({"type":"function","function":{
        "name":alias,"description":format!("MCP {}",hit.full_name()),
        "parameters":{"type":"object","properties":properties,"required":required}
    }});
    Some((alias, def))
}

pub(super) async fn select(w: &mut Worker, base: &[Value]) -> Vec<Value> {
    w.selection.direct.clear();
    let mut defs = base.to_vec();
    let Some(load) = defs
        .iter_mut()
        .find(|t| t["function"]["name"] == "load_tool")
    else {
        return defs;
    };
    let enabled = servers(w).unwrap_or_default();
    if enabled.is_empty() {
        defs.retain(|t| {
            !matches!(
                t["function"]["name"].as_str(),
                Some("load_tool" | "mcp_call" | "mcp_inspect" | "mcp_list")
            )
        });
        return defs;
    }
    let index = catalogs(w, &enabled).await;
    let mut hits = w.selection.rank(&index);
    let pin = w.selection.loaded.lock().unwrap().take();
    if let Some(full) = pin {
        if let Some((id, name)) = full.split_once('/') {
            if let Some(hit) = index
                .iter()
                .filter_map(|c| c.exact(name))
                .find(|h| h.server_id() == id)
            {
                hits.retain(|h| h.full_name() != full);
                hits.insert(0, hit);
            }
        }
    }
    let mut budget = (w.ctx as usize / 24).min(480);
    let mut hints = vec![];
    let mut extra = vec![];
    for hit in hits.into_iter().take(5) {
        if hit.strong {
            if let Some((alias, def)) = direct_definition(&hit) {
                let cost = context::tokens_of(&def);
                if cost <= budget {
                    budget -= cost;
                    extra.push(def);
                    w.selection.direct.insert(alias, hit);
                    continue;
                }
            }
        }
        if hit.full_name().len() + 4 <= budget * 2 {
            budget -= hit.full_name().len() / 2 + 2;
            hints.push(hit.full_name().to_owned());
        }
    }
    if !hints.is_empty() {
        load["function"]["description"] = format!(
            "{} Кандидаты: {}",
            load["function"]["description"].as_str().unwrap_or_default(),
            hints.join(", ")
        )
        .into();
    }
    // Keep the original fallback callable even if not advertised in this request.
    if !extra.is_empty() {
        defs.retain(|t| t["function"]["name"] != "mcp_inspect");
    }
    defs.extend(extra);
    defs
}

pub(super) async fn load(w: &Worker, name: &str) -> ToolOut {
    let name = name.trim();
    if name.is_empty() || name.len() > 260 {
        return ToolOut::fail("Укажи имя инструмента или server_id/tool_name");
    }
    let enabled = match servers(w) {
        Ok(s) => s,
        Err(e) => return ToolOut::fail(e),
    };
    if let Some((id, tool)) = name.split_once('/') {
        if index::identifier(tool) && enabled.iter().any(|s| s.id == id) {
            return super::tools::mcp_inspect_tool(w, &json!({"server_id":id,"tool_name":tool}))
                .await;
        }
    }
    let index = catalogs(w, &enabled).await;
    let mut matches: Vec<_> = index.iter().filter_map(|c| c.exact(name)).collect();
    if matches.len() == 1 && index.len() == enabled.len() {
        let hit = &matches[0];
        return super::tools::mcp_inspect_tool(
            w,
            &json!({"server_id":hit.server_id(),"tool_name":name}),
        )
        .await;
    }
    if matches.is_empty() {
        matches = index::rank(&index, name, "", &[]);
    }
    let names = matches
        .iter()
        .take(5)
        .map(Hit::full_name)
        .collect::<Vec<_>>();
    if names.is_empty() {
        return ToolOut::fail("Нет совпадений. Выбери сервер через mcp_list, затем вызови mcp_list(server_id) для загрузки каталога.");
    }
    ToolOut::ok(
        "Выбор инструмента".into(),
        format!("Уточни полное имя через load_tool: {}", names.join(", ")),
    )
}

pub(super) fn pin(w: &Worker, id: &str, name: &str) {
    *w.selection.loaded.lock().unwrap() = Some(format!("{id}/{name}"));
}
