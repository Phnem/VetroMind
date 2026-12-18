use crate::backends::{BackendManager, ChatCompletionRequest, ChatMessagePayload};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

/// Типы данных портов в Vetro Pipelines (док. 05, раздел 5)
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PortDataType {
    Text,
    Image,
    Video,
    Audio,
    File,
    Json,
    List,
}

impl PortDataType {
    /// Совместимость типов при соединении кружков портов
    pub fn is_compatible_with(self, target: PortDataType) -> bool {
        if self == target {
            return true;
        }
        // JSON можно передать в Text (как сериализованный текст) и наоборот при адаптации
        matches!(
            (self, target),
            (PortDataType::Json, PortDataType::Text)
                | (PortDataType::List, PortDataType::Json)
                | (PortDataType::Text, PortDataType::File)
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortSpec {
    pub id: String,
    pub name: String,
    pub data_type: PortDataType,
    #[serde(default)]
    pub required: bool,
}

/// Экземпляр ноды на полотне Vetro Pipelines (док. 05, раздел 5.1 и 5.2).
/// Одна и та же модель может присутствовать многократно с уникальными `id` и независимым промптом/портами.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineNode {
    pub id: String,
    pub kind: String, // "input" | "model" | "transform" | "map_foreach" | "output"
    pub title: String,
    pub model_id: Option<String>,
    pub model_name: Option<String>,
    pub task_prompt: String,
    pub x: f32,
    pub y: f32,
    pub inputs: Vec<PortSpec>,
    pub outputs: Vec<PortSpec>,
    #[serde(default)]
    pub params: HashMap<String, serde_json::Value>,
}

/// Селектор данных на связи между выходным и входным портом (док. 05, раздел 5.1)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineEdge {
    pub id: String,
    pub from_node: String,
    pub from_port: String,
    pub to_node: String,
    pub to_port: String,
    #[serde(default = "default_selector")]
    pub selector: String, // "full" | "final_text" | "json_field:<key>" | "array_item"
}

fn default_selector() -> String {
    "final_text".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineGraph {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub nodes: Vec<PipelineNode>,
    pub edges: Vec<PipelineEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub severity: String, // "error" | "warning"
    pub node_id: Option<String>,
    pub edge_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledExecutionPlan {
    pub valid: bool,
    pub topological_order: Vec<String>,
    pub issues: Vec<ValidationIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeExecutionResult {
    pub node_id: String,
    pub status: String, // "pending" | "running" | "completed" | "failed" | "skipped"
    pub outputs: HashMap<String, String>,
    pub duration_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRunReport {
    pub pipeline_id: String,
    pub run_id: String,
    pub status: String, // "completed" | "failed"
    pub node_results: Vec<NodeExecutionResult>,
    pub total_duration_ms: u64,
}

/// Детерминированный компилятор визуального графа Vetro Pipelines (док. 05, раздел 5.2).
/// Проверяет DAG (отсутствие циклов), типизацию портов и обязательные входы, формирует порядок исполнения.
pub fn compile_pipeline(graph: &PipelineGraph) -> CompiledExecutionPlan {
    let mut issues = Vec::new();
    let node_map: HashMap<&str, &PipelineNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    let mut in_degree: HashMap<&str, usize> =
        graph.nodes.iter().map(|n| (n.id.as_str(), 0)).collect();
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut connected_inputs: HashSet<(&str, &str)> = HashSet::new();

    for edge in &graph.edges {
        let Some(src_node) = node_map.get(edge.from_node.as_str()) else {
            issues.push(ValidationIssue {
                severity: "error".into(),
                node_id: None,
                edge_id: Some(edge.id.clone()),
                message: format!("Исходная нода '{}' не найдена", edge.from_node),
            });
            continue;
        };
        let Some(dst_node) = node_map.get(edge.to_node.as_str()) else {
            issues.push(ValidationIssue {
                severity: "error".into(),
                node_id: None,
                edge_id: Some(edge.id.clone()),
                message: format!("Целевая нода '{}' не найдена", edge.to_node),
            });
            continue;
        };
        if edge.from_node == edge.to_node {
            issues.push(ValidationIssue {
                severity: "error".into(),
                node_id: Some(edge.from_node.clone()),
                edge_id: Some(edge.id.clone()),
                message: "Циклическая связь ноды на саму себя не допускается в DAG".into(),
            });
            continue;
        }
        let src_port = src_node.outputs.iter().find(|p| p.id == edge.from_port);
        let dst_port = dst_node.inputs.iter().find(|p| p.id == edge.to_port);
        match (src_port, dst_port) {
            (Some(sp), Some(dp)) => {
                if !sp.data_type.is_compatible_with(dp.data_type) {
                    issues.push(ValidationIssue {
                        severity: "error".into(),
                        node_id: Some(dst_node.id.clone()),
                        edge_id: Some(edge.id.clone()),
                        message: format!(
                            "Несовместимые типы портов: {:?} ({}) → {:?} ({})",
                            sp.data_type, sp.name, dp.data_type, dp.name
                        ),
                    });
                }
                connected_inputs.insert((dst_node.id.as_str(), dp.id.as_str()));
                adj.entry(src_node.id.as_str())
                    .or_default()
                    .push(dst_node.id.as_str());
                *in_degree.entry(dst_node.id.as_str()).or_insert(0) += 1;
            }
            _ => {
                issues.push(ValidationIssue {
                    severity: "error".into(),
                    node_id: None,
                    edge_id: Some(edge.id.clone()),
                    message: "Указанный порт связи не найден на ноде".into(),
                });
            }
        }
    }

    // Проверка обязательных входных портов
    for node in &graph.nodes {
        for inp in &node.inputs {
            if inp.required && !connected_inputs.contains(&(node.id.as_str(), inp.id.as_str())) {
                issues.push(ValidationIssue {
                    severity: "warning".into(),
                    node_id: Some(node.id.clone()),
                    edge_id: None,
                    message: format!(
                        "Обязательный вход '{}' ноды '{}' не подключён",
                        inp.name, node.title
                    ),
                });
            }
        }
    }

    // Алгоритм Кана для топологической сортировки и проверки циклов
    let mut queue: VecDeque<&str> = in_degree
        .iter()
        .filter_map(|(&id, &deg)| if deg == 0 { Some(id) } else { None })
        .collect();
    let mut order = Vec::with_capacity(graph.nodes.len());

    while let Some(u) = queue.pop_front() {
        order.push(u.to_string());
        if let Some(neighbors) = adj.get(u) {
            for &v in neighbors {
                if let Some(deg) = in_degree.get_mut(v) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }

    if order.len() != graph.nodes.len() {
        issues.push(ValidationIssue {
            severity: "error".into(),
            node_id: None,
            edge_id: None,
            message: "Обнаружен цикл в графе. В базовой версии Vetro Pipelines поддерживаются только DAG.".into(),
        });
    }

    let has_errors = issues.iter().any(|i| i.severity == "error");
    CompiledExecutionPlan {
        valid: !has_errors,
        topological_order: order,
        issues,
    }
}

/// Подстановка именованных переменных `{{port_name}}` в шаблон промпта ноды (док. 05, раздел 5.1)
pub fn render_prompt_template(template: &str, vars: &HashMap<String, String>) -> String {
    let mut rendered = template.to_string();
    for (k, v) in vars {
        rendered = rendered.replace(&format!("{{{{{k}}}}}"), v);
    }
    rendered
}

/// Исполнитель графа Vetro Pipelines (Workflow Engine)
pub async fn execute_pipeline(
    graph: &PipelineGraph,
    initial_inputs: &HashMap<String, String>,
    backends: &BackendManager,
) -> PipelineRunReport {
    let run_id = uuid::Uuid::new_v4().to_string();
    let start_all = std::time::Instant::now();
    let plan = compile_pipeline(graph);

    if !plan.valid {
        let err_msg = plan
            .issues
            .iter()
            .filter(|i| i.severity == "error")
            .map(|i| i.message.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        return PipelineRunReport {
            pipeline_id: graph.id.clone(),
            run_id,
            status: "failed".into(),
            node_results: vec![NodeExecutionResult {
                node_id: "compiler".into(),
                status: "failed".into(),
                outputs: HashMap::new(),
                duration_ms: 0,
                error: Some(err_msg),
            }],
            total_duration_ms: start_all.elapsed().as_millis() as u64,
        };
    }

    let node_map: HashMap<&str, &PipelineNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    // Хранилище выходов: (node_id, port_id) -> value
    let mut port_values: HashMap<(String, String), String> = HashMap::new();
    let mut failed_nodes: HashSet<String> = HashSet::new();
    let mut results = Vec::new();

    for node_id in &plan.topological_order {
        let Some(node) = node_map.get(node_id.as_str()) else {
            continue;
        };

        // Не запускать зависимые ноды, если родительская упала (док. 05, раздел 5)
        let incoming: Vec<&PipelineEdge> = graph
            .edges
            .iter()
            .filter(|e| e.to_node == node.id)
            .collect();
        if incoming.iter().any(|e| failed_nodes.contains(&e.from_node)) {
            failed_nodes.insert(node.id.clone());
            results.push(NodeExecutionResult {
                node_id: node.id.clone(),
                status: "skipped".into(),
                outputs: HashMap::new(),
                duration_ms: 0,
                error: Some("Пропущено из-за ошибки предыдущей ноды".into()),
            });
            continue;
        }

        // Собираем входные значения по именам и id портов с применением селекторов
        let mut vars: HashMap<String, String> = HashMap::new();
        for inp in &node.inputs {
            if let Some(edge) = incoming.iter().find(|e| e.to_port == inp.id) {
                if let Some(raw_val) =
                    port_values.get(&(edge.from_node.clone(), edge.from_port.clone()))
                {
                    let extracted = apply_selector(raw_val, &edge.selector);
                    vars.insert(inp.name.clone(), extracted.clone());
                    vars.insert(inp.id.clone(), extracted);
                }
            } else if let Some(init_val) = initial_inputs
                .get(&inp.name)
                .or_else(|| initial_inputs.get(&node.id))
            {
                vars.insert(inp.name.clone(), init_val.clone());
            }
        }

        let t0 = std::time::Instant::now();
        let prompt = if node.task_prompt.trim().is_empty() {
            vars.values().cloned().collect::<Vec<_>>().join("\n\n")
        } else {
            render_prompt_template(&node.task_prompt, &vars)
        };

        let exec_outcome: Result<HashMap<String, String>, String> = match node.kind.as_str() {
            "input" => {
                let mut out = HashMap::new();
                let val = initial_inputs
                    .get(&node.id)
                    .cloned()
                    .unwrap_or_else(|| prompt.clone());
                for p in &node.outputs {
                    out.insert(p.id.clone(), val.clone());
                }
                Ok(out)
            }
            "output" | "transform" => {
                let mut out = HashMap::new();
                for p in &node.outputs {
                    out.insert(p.id.clone(), prompt.clone());
                }
                if out.is_empty() {
                    out.insert("result".into(), prompt);
                }
                Ok(out)
            }
            _ => {
                // Модельная нода: если модель запущена — вызываем реальный локальный инференс!
                let target_model = node.model_id.as_deref().unwrap_or("");
                if !target_model.is_empty() && backends.get_running(target_model).await.is_some() {
                    let req = ChatCompletionRequest {
                        model: target_model.to_string(),
                        messages: vec![ChatMessagePayload {
                            role: "user".into(),
                            content: prompt,
                        }],
                        stream: false,
                        temperature: node
                            .params
                            .get("temperature")
                            .and_then(|v| v.as_f64())
                            .map(|v| v as f32),
                        top_p: None,
                        max_tokens: node
                            .params
                            .get("max_tokens")
                            .and_then(|v| v.as_u64())
                            .map(|v| v as u32),
                        reasoning_effort: None,
                    seed: None,
                        chat_id: None,
                    };
                    match backends.complete_once(target_model, &req).await {
                        Ok(answer) => {
                            let mut out = HashMap::new();
                            for p in &node.outputs {
                                out.insert(p.id.clone(), answer.clone());
                            }
                            Ok(out)
                        }
                        Err(e) => Err(e.to_string()),
                    }
                } else {
                    Err(format!(
                        "Модель '{}' не запущена. Запустите её во вкладке «Мои модели» перед выполнением пайплайна.",
                        node.model_name
                            .as_deref()
                            .or(node.model_id.as_deref())
                            .unwrap_or(&node.title)
                    ))
                }
            }
        };

        let dur = t0.elapsed().as_millis() as u64;
        match exec_outcome {
            Ok(outputs) => {
                for (pid, val) in &outputs {
                    port_values.insert((node.id.clone(), pid.clone()), val.clone());
                }
                results.push(NodeExecutionResult {
                    node_id: node.id.clone(),
                    status: "completed".into(),
                    outputs,
                    duration_ms: dur,
                    error: None,
                });
            }
            Err(err) => {
                failed_nodes.insert(node.id.clone());
                results.push(NodeExecutionResult {
                    node_id: node.id.clone(),
                    status: "failed".into(),
                    outputs: HashMap::new(),
                    duration_ms: dur,
                    error: Some(err),
                });
            }
        }
    }

    let overall = if failed_nodes.is_empty() {
        "completed"
    } else {
        "failed"
    };
    PipelineRunReport {
        pipeline_id: graph.id.clone(),
        run_id,
        status: overall.into(),
        node_results: results,
        total_duration_ms: start_all.elapsed().as_millis() as u64,
    }
}

fn apply_selector(raw: &str, selector: &str) -> String {
    if let Some(field) = selector.strip_prefix("json_field:") {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
            if let Some(v) = val.get(field) {
                return match v {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
            }
        }
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiler_validates_multi_branch_dag_and_detects_type_mismatch() {
        let graph = PipelineGraph {
            schema_version: 1,
            id: "p1".into(),
            name: "Video Production".into(),
            description: "LLM -> Image Gen + Video Gen".into(),
            nodes: vec![
                PipelineNode {
                    id: "llm".into(),
                    kind: "model".into(),
                    title: "Scene Planner LLM".into(),
                    model_id: Some("m1".into()),
                    model_name: Some("Qwen2.5".into()),
                    task_prompt: "Split {{idea}} into scenes".into(),
                    x: 100.0,
                    y: 100.0,
                    inputs: vec![PortSpec {
                        id: "in_idea".into(),
                        name: "idea".into(),
                        data_type: PortDataType::Text,
                        required: false,
                    }],
                    outputs: vec![
                        PortSpec {
                            id: "out_chars".into(),
                            name: "character_prompts".into(),
                            data_type: PortDataType::Json,
                            required: false,
                        },
                        PortSpec {
                            id: "out_scenes".into(),
                            name: "scenes".into(),
                            data_type: PortDataType::Json,
                            required: false,
                        },
                    ],
                    params: HashMap::new(),
                },
                PipelineNode {
                    id: "img".into(),
                    kind: "model".into(),
                    title: "Character Refs".into(),
                    model_id: Some("m2".into()),
                    model_name: Some("FLUX".into()),
                    task_prompt: "{{character_prompts}}".into(),
                    x: 400.0,
                    y: 60.0,
                    inputs: vec![PortSpec {
                        id: "in_chars".into(),
                        name: "character_prompts".into(),
                        data_type: PortDataType::Json,
                        required: true,
                    }],
                    outputs: vec![PortSpec {
                        id: "out_refs".into(),
                        name: "references".into(),
                        data_type: PortDataType::Image,
                        required: false,
                    }],
                    params: HashMap::new(),
                },
                PipelineNode {
                    id: "vid".into(),
                    kind: "model".into(),
                    title: "Video Gen".into(),
                    model_id: Some("m3".into()),
                    model_name: Some("Wan2.1".into()),
                    task_prompt: "{{scenes}}".into(),
                    x: 700.0,
                    y: 120.0,
                    inputs: vec![
                        PortSpec {
                            id: "in_scenes".into(),
                            name: "scenes".into(),
                            data_type: PortDataType::Json,
                            required: true,
                        },
                        PortSpec {
                            id: "in_refs".into(),
                            name: "references".into(),
                            data_type: PortDataType::Image,
                            required: true,
                        },
                    ],
                    outputs: vec![PortSpec {
                        id: "out_video".into(),
                        name: "video".into(),
                        data_type: PortDataType::Video,
                        required: false,
                    }],
                    params: HashMap::new(),
                },
            ],
            edges: vec![
                PipelineEdge {
                    id: "e1".into(),
                    from_node: "llm".into(),
                    from_port: "out_chars".into(),
                    to_node: "img".into(),
                    to_port: "in_chars".into(),
                    selector: "json_field:characters".into(),
                },
                PipelineEdge {
                    id: "e2".into(),
                    from_node: "llm".into(),
                    from_port: "out_scenes".into(),
                    to_node: "vid".into(),
                    to_port: "in_scenes".into(),
                    selector: "json_field:scenes".into(),
                },
                PipelineEdge {
                    id: "e3".into(),
                    from_node: "img".into(),
                    from_port: "out_refs".into(),
                    to_node: "vid".into(),
                    to_port: "in_refs".into(),
                    selector: "full".into(),
                },
            ],
        };

        let plan = compile_pipeline(&graph);
        assert!(plan.valid, "issues: {:?}", plan.issues);
        assert_eq!(plan.topological_order, vec!["llm", "img", "vid"]);

        // Now add a cycle vid -> llm and ensure compiler catches it!
        let mut cyclic = graph.clone();
        cyclic.edges.push(PipelineEdge {
            id: "e_cycle".into(),
            from_node: "vid".into(),
            from_port: "out_video".into(),
            to_node: "llm".into(),
            to_port: "in_idea".into(),
            selector: "full".into(),
        });
        let cyclic_plan = compile_pipeline(&cyclic);
        assert!(!cyclic_plan.valid);
    }
}
