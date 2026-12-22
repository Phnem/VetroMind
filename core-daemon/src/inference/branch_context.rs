//! Active Branch Causal Context Pruning (Stage 10: `docs/roadmap/10-inference.md`).
//!
//! Builds a derived prompt view for the active branch without mutating SQLite history:
//! - Classifies completed tool-call/result groups (`ActiveDecision`, `DeadEnd`, `CancelledHypothesis`, `Uncertain`).
//! - Collapses ONLY completed dead-end/cancelled groups that are explicitly refuted AND have zero
//!   active downstream dependents, keeping paired tool_call/result integrity and a compact summary
//!   with reveal reference (e.g. `Пробовали X, отклонили после ошибки Z [ref:g3]`).
//! - NEVER removes user words, system constraints, decision cards, unfinished actions, or uncertain groups.
//! - Computes `first_changed_index` for batch KV prefix rebuild and invalidates on branch switch.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CausalClass {
    ActiveDecision,
    DeadEnd,
    CancelledHypothesis,
    Uncertain,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchStep {
    pub step_id: String,
    /// "system" | "user" | "assistant" | "card" | "tool_group"
    pub kind: String,
    pub content: String,
    pub completed: bool,
    pub explicitly_refuted: bool,
    #[serde(default)]
    pub refutation_reason: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub confidence: f32, // 0.0..=1.0
    pub branch_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrunedContextView {
    pub branch_id: String,
    pub messages: Vec<BranchStep>,
    pub collapsed_groups: Vec<String>,
    pub first_changed_index: Option<usize>,
    pub estimated_chars_saved: usize,
}

pub fn classify_step(step: &BranchStep, depended_by_active: bool) -> CausalClass {
    if step.kind != "tool_group" || !step.completed || depended_by_active || step.confidence < 0.80 {
        return if step.kind == "tool_group" && step.confidence < 0.80 {
            CausalClass::Uncertain
        } else {
            CausalClass::ActiveDecision
        };
    }
    if step.explicitly_refuted {
        let reason = step.refutation_reason.as_deref().unwrap_or("").to_ascii_lowercase();
        if reason.contains("отмен") || reason.contains("cancel") {
            CausalClass::CancelledHypothesis
        } else {
            CausalClass::DeadEnd
        }
    } else {
        CausalClass::ActiveDecision
    }
}

/// Builds a derived pruned prompt view for `active_branch_id`, never deleting user messages,
/// system constraints, decision cards, incomplete steps, or steps depended on by active steps.
pub fn build_derived_branch_context(
    active_branch_id: &str,
    path_steps: &[BranchStep],
) -> PrunedContextView {
    // 1. Collect IDs referenced by any non-refuted or protected step.
    let mut active_deps: HashSet<&str> = HashSet::new();
    for s in path_steps {
        if s.branch_id != active_branch_id {
            continue;
        }
        let is_active = s.kind != "tool_group" || !s.explicitly_refuted || !s.completed;
        if is_active {
            for dep in &s.depends_on {
                active_deps.insert(dep.as_str());
            }
        }
    }

    let mut out = Vec::with_capacity(path_steps.len());
    let mut collapsed_groups = Vec::new();
    let mut first_changed_index: Option<usize> = None;
    let mut estimated_chars_saved = 0usize;

    for (idx, step) in path_steps.iter().enumerate() {
        if step.branch_id != active_branch_id {
            // Switching branches invalidates steps from other branches cleanly.
            if first_changed_index.is_none() {
                first_changed_index = Some(idx);
            }
            continue;
        }
        let has_dep = active_deps.contains(step.step_id.as_str());
        let class = classify_step(step, has_dep);
        if matches!(class, CausalClass::DeadEnd | CausalClass::CancelledHypothesis) {
            if first_changed_index.is_none() {
                first_changed_index = Some(out.len());
            }
            let reason = step
                .refutation_reason
                .as_deref()
                .filter(|r| !r.trim().is_empty())
                .unwrap_or("отклонено");
            let compact = format!(
                "[Свёрнутая группа {} · {} · раскрыть: ref:{}]",
                step.step_id, reason, step.step_id
            );
            estimated_chars_saved += step.content.len().saturating_sub(compact.len());
            collapsed_groups.push(step.step_id.clone());
            let mut summarized = step.clone();
            summarized.content = compact;
            out.push(summarized);
        } else {
            out.push(step.clone());
        }
    }

    PrunedContextView {
        branch_id: active_branch_id.to_owned(),
        messages: out,
        collapsed_groups,
        first_changed_index,
        estimated_chars_saved,
    }
}

/// Collapses older completed failed tool-result entries in `tail` when a subsequent call to the
/// same tool in the active run succeeded, keeping `tool_call`/`tool` message pairing 100% intact
/// and never modifying user words, system messages, or `ask_user` cards.
pub fn collapse_superseded_failed_tail_results(tail: &mut [serde_json::Value], keep_recent: usize) -> usize {
    let result_indices: Vec<usize> = tail
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m["role"] == "tool"
                || m["content"]
                    .as_str()
                    .is_some_and(|c| c.starts_with("<tool_response"))
        })
        .map(|(i, _)| i)
        .collect();
    let Some(cutoff_pos) = result_indices.len().checked_sub(keep_recent + 1) else {
        return 0;
    };

    let tool_name_of = |m: &serde_json::Value| -> String {
        if let Some(n) = m["name"].as_str() {
            return n.to_owned();
        }
        if let Some(c) = m["content"].as_str() {
            if let Some(rest) = c.strip_prefix("<tool_response name=\"") {
                if let Some((n, _)) = rest.split_once('"') {
                    return n.to_owned();
                }
            }
        }
        String::new()
    };
    let is_failed = |m: &serde_json::Value| -> bool {
        let c = m["content"].as_str().unwrap_or_default();
        c.contains("\nОшибка:") || c.starts_with("Ошибка:")
    };

    // Build causal steps for all tool results so `build_derived_branch_context` decides safely.
    let mut steps = Vec::with_capacity(result_indices.len());
    for (ord, &idx) in result_indices.iter().enumerate() {
        let tname = tool_name_of(&tail[idx]);
        let failed = is_failed(&tail[idx]);
        let superseded = ord <= cutoff_pos
            && failed
            && tname != "ask_user"
            && !tname.is_empty()
            && result_indices[ord + 1..]
                .iter()
                .any(|&later| tool_name_of(&tail[later]) == tname && !is_failed(&tail[later]));
        steps.push(BranchStep {
            step_id: format!("t{ord}"),
            kind: if tname == "ask_user" { "card".into() } else { "tool_group".into() },
            content: tail[idx]["content"].as_str().unwrap_or_default().to_owned(),
            completed: true,
            explicitly_refuted: superseded,
            refutation_reason: superseded.then(|| format!("Попытка {tname} отклонена после ошибки и заменена рабочей")),
            depends_on: Vec::new(),
            confidence: if superseded { 0.95 } else { 1.0 },
            branch_id: "active".into(),
        });
    }

    let view = build_derived_branch_context("active", &steps);
    let mut collapsed = 0usize;
    for (msg_step, &idx) in view.messages.iter().zip(result_indices.iter()) {
        if view.collapsed_groups.contains(&msg_step.step_id) {
            let orig = tail[idx]["content"].as_str().unwrap_or_default();
            if orig.len() > msg_step.content.len() + 64 {
                let replacement = if tail[idx]["role"] == "user" && orig.ends_with("</tool_response>") {
                    let tname = tool_name_of(&tail[idx]);
                    format!("<tool_response name=\"{tname}\">\n{}\n</tool_response>", msg_step.content)
                } else {
                    msg_step.content.clone()
                };
                tail[idx]["content"] = serde_json::Value::String(replacement);
                collapsed += 1;
            }
        }
    }
    collapsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prunes_only_refuted_independent_completed_tool_groups_and_preserves_user_cards_and_low_confidence() {
        let steps = vec![
            BranchStep {
                step_id: "s0".into(),
                kind: "system".into(),
                content: "System rules".into(),
                completed: true,
                explicitly_refuted: false,
                refutation_reason: None,
                depends_on: vec![],
                confidence: 1.0,
                branch_id: "b1".into(),
            },
            BranchStep {
                step_id: "u1".into(),
                kind: "user".into(),
                content: "Fix parser".into(),
                completed: true,
                explicitly_refuted: true, // even if flagged, user words are NEVER pruned!
                refutation_reason: Some("ignored".into()),
                depends_on: vec![],
                confidence: 1.0,
                branch_id: "b1".into(),
            },
            BranchStep {
                step_id: "g1".into(),
                kind: "tool_group".into(),
                content: "Huge dead-end attempt X with 500 chars of error trace...".repeat(10),
                completed: true,
                explicitly_refuted: true,
                refutation_reason: Some("Пробовали X, отклонили после ошибки Z".into()),
                depends_on: vec![],
                confidence: 0.95,
                branch_id: "b1".into(),
            },
            BranchStep {
                step_id: "g2".into(),
                kind: "tool_group".into(),
                content: "Low confidence refuted item must stay intact".into(),
                completed: true,
                explicitly_refuted: true,
                refutation_reason: Some("maybe".into()),
                depends_on: vec![],
                confidence: 0.45,
                branch_id: "b1".into(),
            },
            BranchStep {
                step_id: "g3".into(),
                kind: "tool_group".into(),
                content: "Depended on by final step -> must stay!".into(),
                completed: true,
                explicitly_refuted: true,
                refutation_reason: Some("replaced".into()),
                depends_on: vec![],
                confidence: 0.99,
                branch_id: "b1".into(),
            },
            BranchStep {
                step_id: "a1".into(),
                kind: "assistant".into(),
                content: "Final fix using g3".into(),
                completed: true,
                explicitly_refuted: false,
                refutation_reason: None,
                depends_on: vec!["g3".into()],
                confidence: 1.0,
                branch_id: "b1".into(),
            },
        ];

        let view = build_derived_branch_context("b1", &steps);
        assert_eq!(view.collapsed_groups, vec!["g1"]);
        assert_eq!(view.first_changed_index, Some(2));
        assert!(view.estimated_chars_saved > 400);
        assert_eq!(view.messages[1].content, "Fix parser");
        assert!(view.messages[2].content.contains("Пробовали X, отклонили после ошибки Z"));
        assert_eq!(view.messages[3].content, "Low confidence refuted item must stay intact");
        assert_eq!(view.messages[4].content, "Depended on by final step -> must stay!");
    }
}
