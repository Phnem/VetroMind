//! Non-Blocking Optimistic Fork state machine (Stage 9: `docs/roadmap/09-workspaces.md#optimistic-fork`).
//!
//! Strict safety invariants:
//! 1. NEVER forks on mandatory permission/approval cards or mixed cards (strictest rule wins).
//! 2. Silence NEVER grants permissions; `wait_for_me` or missing required data keeps the run paused.
//! 3. Atomic first-transition lock per `question_id`: prevents both early user reply and timer
//!    expiration from launching two works simultaneously.
//! 4. Maximum ONE speculative fork per task (no nested forks), with hard time/token/disk limits.
//! 5. Inside an optimistic fork, ONLY pure local reads/edits/local build/tests are allowed:
//!    network, secrets, cloud models, Freefall/desktop, publish, payments, git push, MCP sessions,
//!    and one-time permits are strictly forbidden.
//! 6. NEVER auto-merges by timer; applying checks base revisions + Stage 8 policy and surfaces
//!    conflicts if the original project changed on disk.

use super::store::{BranchDiffReport, BranchWorkspace};
use crate::db::Database;
use anyhow::{anyhow, bail, ensure, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[allow(dead_code)]
pub const DEFAULT_FORK_DELAY_MS: i64 = 12_000;
pub const DEFAULT_FORK_TTL_MS: i64 = 24 * 60 * 60 * 1000;
pub const DEFAULT_FORK_MAX_TOKENS: u64 = 16_000;
pub const DEFAULT_FORK_MAX_DISK_BYTES: u64 = 64 * 1024 * 1024;
pub const DEFAULT_FORK_MAX_TIME_MS: i64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkCandidate {
    pub question_id: String,
    pub task_id: String,
    pub project_id: String,
    pub card_type: String, // "ask" | "approval" | "mixed"
    pub wait_for_me: bool,
    pub missing_required_data: bool,
    pub isolation_available: bool,
    pub project_enabled: bool,
    pub options: Vec<ForkOption>,
    #[serde(default)]
    pub preferred_option: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkOption {
    pub id: String,
    pub label: String,
    pub reversible_local: bool,
    pub estimated_diff_lines: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForkEligibility {
    Eligible {
        chosen_option_id: String,
        rationale: String,
    },
    MustWait {
        reason: String,
    },
}

/// Decides whether an unanswered question may launch a single reversible local optimistic fork.
pub fn evaluate_fork_eligibility(c: &ForkCandidate) -> ForkEligibility {
    if !c.project_enabled {
        return ForkEligibility::MustWait {
            reason: "Оптимистичный форк не включён в проекте".into(),
        };
    }
    if c.card_type != "ask" {
        return ForkEligibility::MustWait {
            reason: "Карточка требует обязательного разрешения (молчание никогда не выдаёт права)".into(),
        };
    }
    if c.wait_for_me {
        return ForkEligibility::MustWait {
            reason: "Пользователь указал «дождись меня»".into(),
        };
    }
    if c.missing_required_data {
        return ForkEligibility::MustWait {
            reason: "Недостаточно обязательных данных для безопасного выбора".into(),
        };
    }
    if !c.isolation_available {
        return ForkEligibility::MustWait {
            reason: "Изолированная рабочая копия недоступна".into(),
        };
    }

    let safe_opts: Vec<&ForkOption> = c.options.iter().filter(|o| o.reversible_local).collect();
    if safe_opts.is_empty() {
        return ForkEligibility::MustWait {
            reason: "Нет локальных обратимых вариантов".into(),
        };
    }

    // 1. Explicit project preference wins if safe.
    if let Some(pref) = c.preferred_option.as_deref() {
        if let Some(found) = safe_opts.iter().find(|o| o.id == pref || o.label == pref) {
            return ForkEligibility::Eligible {
                chosen_option_id: found.id.clone(),
                rationale: format!("Выбран вариант «{}» по явным предпочтениям проекта", found.label),
            };
        }
    }

    // 2. Otherwise pick the strictly smallest reversible diff; on a tie without rationale -> wait!
    let mut sorted = safe_opts;
    sorted.sort_by_key(|o| o.estimated_diff_lines);
    if sorted.len() == 1 || sorted[0].estimated_diff_lines < sorted[1].estimated_diff_lines {
        return ForkEligibility::Eligible {
            chosen_option_id: sorted[0].id.clone(),
            rationale: format!(
                "Выбран вариант «{}» с минимальным объёмом изменений (~{} строк)",
                sorted[0].label, sorted[0].estimated_diff_lines
            ),
        };
    }

    ForkEligibility::MustWait {
        reason: "Варианты равнозначны без явного предпочтения проекта — ждём ответа пользователя".into(),
    }
}

/// Checks whether a tool/action is permitted inside an optimistic fork sandbox.
/// Strictly blocks network, secrets, cloud models, Freefall/desktop, publish, payments, git push, MCP.
pub fn allow_action_in_optimistic_fork(tool_id: &str, action: &str, command: Option<&str>) -> Result<()> {
    let tool = tool_id.trim().to_ascii_lowercase();
    let act = action.trim().to_ascii_lowercase();

    if tool.starts_with("mcp")
        || tool.contains("freefall")
        || tool.contains("web_")
        || tool == "browser"
        || tool.contains("secret")
        || tool == "dotenv_export"
        || tool == "install_skill"
        || tool == "generate_media"
        || tool == "timer_set"
        || matches!(act.as_str(), "publish" | "pay" | "export" | "push")
    {
        bail!("Действие «{tool_id}» запрещено внутри оптимистичного форка (внешний эффект/сеть/секреты)");
    }

    if tool == "run_command" || act == "exec" {
        let cmd = command.unwrap_or("").to_ascii_lowercase();
        let forbidden = [
            "git push",
            "git commit",
            "git checkout",
            "git reset",
            "curl ",
            "wget ",
            "invoke-webrequest",
            "ssh ",
            "scp ",
            "npm publish",
            "cargo publish",
            "docker ",
            "sudo ",
            "..",
            ".git/",
            ".git\\",
        ];
        if forbidden.iter().any(|tok| cmd.contains(tok)) {
            bail!("Команда запрещена внутри оптимистичного форка (сеть, Git или выход из копии)");
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimisticForkRecord {
    pub question_id: String,
    pub task_id: String,
    pub project_id: String,
    pub branch_id: Option<String>,
    /// "waiting" | "user_answered_early" | "fork_running" | "fork_ready" | "applied" | "switched_to_alt" | "discarded" | "interrupted"
    pub status: String,
    pub chosen_option: Option<String>,
    pub rationale: Option<String>,
    pub final_choice: Option<String>,
    pub test_report: Option<String>,
    pub max_time_ms: i64,
    pub max_tokens: u64,
    pub max_disk_bytes: u64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransitionOutcome {
    UserWonEarly,
    ForkStarted { branch_id: String },
    AlreadyClaimed { current_status: String },
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS optimistic_forks (
            question_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            branch_id TEXT,
            status TEXT NOT NULL,
            chosen_option TEXT,
            rationale TEXT,
            final_choice TEXT,
            test_report TEXT,
            max_time_ms INTEGER NOT NULL,
            max_tokens INTEGER NOT NULL,
            max_disk_bytes INTEGER NOT NULL,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_optimistic_forks_task ON optimistic_forks(task_id, status);
        "#,
    )?;
    Ok(())
}

fn row_to_fork(r: &rusqlite::Row<'_>) -> rusqlite::Result<OptimisticForkRecord> {
    Ok(OptimisticForkRecord {
        question_id: r.get(0)?,
        task_id: r.get(1)?,
        project_id: r.get(2)?,
        branch_id: r.get(3)?,
        status: r.get(4)?,
        chosen_option: r.get(5)?,
        rationale: r.get(6)?,
        final_choice: r.get(7)?,
        test_report: r.get(8)?,
        max_time_ms: r.get(9)?,
        max_tokens: r.get::<_, i64>(10)? as u64,
        max_disk_bytes: r.get::<_, i64>(11)? as u64,
        created_at_ms: r.get(12)?,
        updated_at_ms: r.get(13)?,
    })
}

/// Registers a waiting preference question immediately when its card is shown.
pub fn register_waiting_question(
    db: &Database,
    question_id: &str,
    task_id: &str,
    project_id: &str,
    now: i64,
) -> Result<OptimisticForkRecord> {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO optimistic_forks(question_id, task_id, project_id, branch_id, status, max_time_ms, max_tokens, max_disk_bytes, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, NULL, 'waiting', ?4, ?5, ?6, ?7, ?7)",
            params![
                question_id,
                task_id,
                project_id,
                DEFAULT_FORK_MAX_TIME_MS,
                DEFAULT_FORK_MAX_TOKENS as i64,
                DEFAULT_FORK_MAX_DISK_BYTES as i64,
                now
            ],
        )?;
        Ok(conn.query_row(
            "SELECT question_id, task_id, project_id, branch_id, status, chosen_option, rationale, final_choice, test_report, max_time_ms, max_tokens, max_disk_bytes, created_at_ms, updated_at_ms
             FROM optimistic_forks WHERE question_id=?1",
            [question_id],
            row_to_fork,
        )?)
    })
}

/// Atomically claims the question for an early user answer (before the fork timer fires).
pub fn claim_early_user_answer(
    db: &Database,
    question_id: &str,
    user_choice: &str,
    now: i64,
) -> Result<TransitionOutcome> {
    db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT status FROM optimistic_forks WHERE question_id=?1",
                [question_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(status) = current else {
            bail!("Вопрос {question_id} не найден");
        };
        if status != "waiting" {
            return Ok(TransitionOutcome::AlreadyClaimed {
                current_status: status,
            });
        }
        let changed = tx.execute(
            "UPDATE optimistic_forks SET status='user_answered_early', final_choice=?2, updated_at_ms=?3
             WHERE question_id=?1 AND status='waiting'",
            params![question_id, user_choice, now],
        )?;
        tx.commit()?;
        if changed == 1 {
            Ok(TransitionOutcome::UserWonEarly)
        } else {
            Ok(TransitionOutcome::AlreadyClaimed {
                current_status: "claimed".into(),
            })
        }
    })
}

/// Atomically transitions a `waiting` question into `fork_running` and creates an isolated branch DB.
/// Guarantees:
/// - At most ONE of (`claim_early_user_answer`, `start_optimistic_fork`) can succeed per `question_id`.
/// - At most ONE active/ready optimistic fork per `task_id` (no nested forks!).
pub fn start_optimistic_fork(
    db: &Database,
    data_dir: &Path,
    candidate: &ForkCandidate,
    base_commit: Option<String>,
    now: i64,
) -> Result<TransitionOutcome> {
    let (chosen_option_id, rationale) = match evaluate_fork_eligibility(candidate) {
        ForkEligibility::Eligible {
            chosen_option_id,
            rationale,
        } => (chosen_option_id, rationale),
        ForkEligibility::MustWait { reason } => bail!("{reason}"),
    };

    // First atomically reserve the slot in SQLite (prevents double-fork race with user reply!).
    let reserved = db.with_conn_mut(|conn| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT status FROM optimistic_forks WHERE question_id=?1",
                [&candidate.question_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(status) = current else {
            bail!("Вопрос {} не зарегистрирован", candidate.question_id);
        };
        if status != "waiting" {
            return Ok(Err(status));
        }
        // Enforce single speculative fork per task (no nested forks!).
        let active_in_task: i64 = tx.query_row(
            "SELECT COUNT(*) FROM optimistic_forks
             WHERE task_id=?1 AND status IN ('fork_running','fork_ready')",
            [&candidate.task_id],
            |r| r.get(0),
        )?;
        ensure!(
            active_in_task == 0,
            "Для задачи уже существует активный оптимистичный форк (вложенные развилки запрещены)"
        );
        let changed = tx.execute(
            "UPDATE optimistic_forks
             SET status='fork_running', chosen_option=?2, rationale=?3, updated_at_ms=?4
             WHERE question_id=?1 AND status='waiting'",
            params![candidate.question_id, chosen_option_id, rationale, now],
        )?;
        tx.commit()?;
        Ok(if changed == 1 { Ok(()) } else { Err("claimed".into()) })
    })?;

    if let Err(current_status) = reserved {
        return Ok(TransitionOutcome::AlreadyClaimed { current_status });
    }

    let ws = BranchWorkspace::create(
        data_dir,
        &candidate.project_id,
        base_commit,
        None,
        Some(format!("Option {chosen_option_id}: {rationale}")),
        DEFAULT_FORK_TTL_MS,
    )?;
    let branch_id = ws.branch_id.clone();

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE optimistic_forks SET branch_id=?2, updated_at_ms=?3 WHERE question_id=?1",
            params![candidate.question_id, branch_id, now],
        )?;
        Ok(())
    })?;

    Ok(TransitionOutcome::ForkStarted { branch_id })
}

pub fn mark_fork_ready(
    db: &Database,
    data_dir: &Path,
    question_id: &str,
    test_report: &str,
    now: i64,
) -> Result<OptimisticForkRecord> {
    let rec = get_fork(db, question_id)?.ok_or_else(|| anyhow!("Форк не найден"))?;
    ensure!(rec.status == "fork_running", "Форк не в состоянии выполнения ({})", rec.status);
    if let Some(ref bid) = rec.branch_id {
        if let Ok(ws) = BranchWorkspace::open(data_dir, bid) {
            let _ = ws.set_status("ready", None);
        }
    }
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE optimistic_forks SET status='fork_ready', test_report=?2, updated_at_ms=?3 WHERE question_id=?1",
            params![question_id, test_report, now],
        )?;
        Ok(())
    })?;
    get_fork(db, question_id)?.ok_or_else(|| anyhow!("Форк не найден"))
}

/// Applies the completed/running fork to `project_root` ONLY after checking base revisions for
/// conflicts. Never called automatically by any timer!
pub fn apply_fork(
    db: &Database,
    data_dir: &Path,
    question_id: &str,
    project_root: &Path,
    approved: Option<&str>,
    now: i64,
) -> Result<(Vec<String>, BranchDiffReport)> {
    let rec = get_fork(db, question_id)?.ok_or_else(|| anyhow!("Форк не найден"))?;
    ensure!(
        matches!(rec.status.as_str(), "fork_ready" | "fork_running" | "interrupted"),
        "Форк нельзя применить из состояния «{}»",
        rec.status
    );
    let bid = rec
        .branch_id
        .as_deref()
        .ok_or_else(|| anyhow!("У форка отсутствует изолированная ветка"))?;
    let ws = BranchWorkspace::open(data_dir, bid)?;
    let diff = ws.diff_against_project(project_root)?;
    if diff.has_conflicts {
        return Ok((Vec::new(), diff));
    }
    let applied = ws.apply_reviewed(project_root, approved)?;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE optimistic_forks SET status='applied', final_choice=chosen_option, updated_at_ms=?2 WHERE question_id=?1",
            params![question_id, now],
        )?;
        Ok(())
    })?;
    Ok((applied, diff))
}

/// Discards the fork (or switches to alternative B), cleaning up temporary branch storage without
/// touching the original project folder.
pub fn discard_or_switch_fork(
    db: &Database,
    data_dir: &Path,
    question_id: &str,
    switch_to_option: Option<&str>,
    now: i64,
) -> Result<OptimisticForkRecord> {
    let rec = get_fork(db, question_id)?.ok_or_else(|| anyhow!("Форк не найден"))?;
    if let Some(ref bid) = rec.branch_id {
        if let Ok(ws) = BranchWorkspace::open(data_dir, bid) {
            let _ = ws.discard();
        }
    }
    let (next_status, choice) = match switch_to_option {
        Some(opt) => ("switched_to_alt", opt),
        None => ("discarded", "discarded"),
    };
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE optimistic_forks SET status=?2, final_choice=?3, updated_at_ms=?4 WHERE question_id=?1",
            params![question_id, next_status, choice, now],
        )?;
        Ok(())
    })?;
    get_fork(db, question_id)?.ok_or_else(|| anyhow!("Форк не найден"))
}

/// Called on host startup: marks any in-flight `fork_running` records as `interrupted` without
/// replaying commands, so the user sees the unfinished copy cleanly.
pub fn mark_interrupted_on_startup(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE optimistic_forks SET status='interrupted', updated_at_ms=?1 WHERE status='fork_running'",
            [now],
        )?)
    })
}

pub fn get_fork(db: &Database, question_id: &str) -> Result<Option<OptimisticForkRecord>> {
    db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT question_id, task_id, project_id, branch_id, status, chosen_option, rationale, final_choice, test_report, max_time_ms, max_tokens, max_disk_bytes, created_at_ms, updated_at_ms
                 FROM optimistic_forks WHERE question_id=?1",
                [question_id],
                row_to_fork,
            )
            .optional()?)
    })
}

pub fn list_forks(db: &Database, task_id: Option<&str>) -> Result<Vec<OptimisticForkRecord>> {
    db.with_conn(|conn| {
        let mut out = Vec::new();
        if let Some(tid) = task_id {
            let mut stmt = conn.prepare(
                "SELECT question_id, task_id, project_id, branch_id, status, chosen_option, rationale, final_choice, test_report, max_time_ms, max_tokens, max_disk_bytes, created_at_ms, updated_at_ms
                 FROM optimistic_forks WHERE task_id=?1 ORDER BY created_at_ms DESC",
            )?;
            for r in stmt.query_map([tid], row_to_fork)? {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT question_id, task_id, project_id, branch_id, status, chosen_option, rationale, final_choice, test_report, max_time_ms, max_tokens, max_disk_bytes, created_at_ms, updated_at_ms
                 FROM optimistic_forks ORDER BY created_at_ms DESC LIMIT 50",
            )?;
            for r in stmt.query_map([], row_to_fork)? {
                out.push(r?);
            }
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_candidate(qid: &str, task_id: &str, card_type: &str) -> ForkCandidate {
        ForkCandidate {
            question_id: qid.into(),
            task_id: task_id.into(),
            project_id: "proj-1".into(),
            card_type: card_type.into(),
            wait_for_me: false,
            missing_required_data: false,
            isolation_available: true,
            project_enabled: true,
            options: vec![
                ForkOption {
                    id: "A".into(),
                    label: "Minimal local patch".into(),
                    reversible_local: true,
                    estimated_diff_lines: 12,
                },
                ForkOption {
                    id: "B".into(),
                    label: "Full rewrite".into(),
                    reversible_local: true,
                    estimated_diff_lines: 200,
                },
            ],
            preferred_option: None,
        }
    }

    #[test]
    fn eligibility_blocks_approvals_mixed_cards_wait_for_me_and_unsafe_fork_actions() {
        assert!(matches!(
            evaluate_fork_eligibility(&sample_candidate("q1", "t1", "approval")),
            ForkEligibility::MustWait { .. }
        ));
        assert!(matches!(
            evaluate_fork_eligibility(&sample_candidate("q1", "t1", "mixed")),
            ForkEligibility::MustWait { .. }
        ));
        let mut wait = sample_candidate("q1", "t1", "ask");
        wait.wait_for_me = true;
        assert!(matches!(evaluate_fork_eligibility(&wait), ForkEligibility::MustWait { .. }));

        // Equal diff sizes with no project preference -> must wait!
        let mut tie = sample_candidate("q1", "t1", "ask");
        tie.options[1].estimated_diff_lines = 12;
        assert!(matches!(evaluate_fork_eligibility(&tie), ForkEligibility::MustWait { .. }));

        // Clear minimal-diff winner -> eligible!
        assert!(matches!(
            evaluate_fork_eligibility(&sample_candidate("q1", "t1", "ask")),
            ForkEligibility::Eligible { chosen_option_id, .. } if chosen_option_id == "A"
        ));

        // Sandbox enforcement inside optimistic fork:
        assert!(allow_action_in_optimistic_fork("read_file", "read", None).is_ok());
        assert!(allow_action_in_optimistic_fork("splice_edit", "edit", None).is_ok());
        assert!(allow_action_in_optimistic_fork("run_command", "exec", Some("cargo test --offline")).is_ok());
        assert!(allow_action_in_optimistic_fork("run_command", "exec", Some("git push origin main")).is_err());
        assert!(allow_action_in_optimistic_fork("run_command", "exec", Some("curl https://example.com")).is_err());
        assert!(allow_action_in_optimistic_fork("mcp_call", "call", None).is_err());
        assert!(allow_action_in_optimistic_fork("freefall_click", "click", None).is_err());
        assert!(allow_action_in_optimistic_fork("secret_store", "store", None).is_err());
    }

    #[test]
    fn atomic_boundary_race_no_nested_fork_conflict_detection_and_restart_recovery() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("app.rs"), b"fn main() {}\n").unwrap();

        let db = Database::in_memory().unwrap();
        let t0 = 1_800_000_000_000i64;

        // 1) User answers early (e.g. at 2s) -> timer trying to fork afterwards gets AlreadyClaimed, NO branch created!
        register_waiting_question(&db, "q-early", "task-1", "proj-1", t0).unwrap();
        assert_eq!(
            claim_early_user_answer(&db, "q-early", "B", t0 + 2_000).unwrap(),
            TransitionOutcome::UserWonEarly
        );
        let late_timer = start_optimistic_fork(
            &db,
            &data_dir,
            &sample_candidate("q-early", "task-1", "ask"),
            None,
            t0 + 12_000,
        )
        .unwrap();
        assert!(matches!(late_timer, TransitionOutcome::AlreadyClaimed { .. }));

        // 2) Timer fires at 12s -> starts fork A; nested second fork in same task MUST fail!
        register_waiting_question(&db, "q-fork", "task-2", "proj-1", t0).unwrap();
        let started = start_optimistic_fork(
            &db,
            &data_dir,
            &sample_candidate("q-fork", "task-2", "ask"),
            Some("commit-1".into()),
            t0 + 12_000,
        )
        .unwrap();
        let branch_id = match started {
            TransitionOutcome::ForkStarted { branch_id } => branch_id,
            other => panic!("expected ForkStarted, got {other:?}"),
        };

        // Nested fork in same task-2 rejected!
        register_waiting_question(&db, "q-nested", "task-2", "proj-1", t0 + 13_000).unwrap();
        assert!(start_optimistic_fork(
            &db,
            &data_dir,
            &sample_candidate("q-nested", "task-2", "ask"),
            None,
            t0 + 25_000,
        )
        .is_err());

        // Write speculative edit into isolated branch (original project MUST stay untouched!).
        {
            let ws = BranchWorkspace::open(&data_dir, &branch_id).unwrap();
            ws.put_file("app.rs", b"fn main() { println!(\"A\"); }\n", 0o644, Some(b"fn main() {}\n"))
                .unwrap();
        }
        assert_eq!(std::fs::read(proj.join("app.rs")).unwrap(), b"fn main() {}\n");

        // 3) Restart interrupts running fork without replaying; 20 minutes of silence NEVER auto-merges!
        assert_eq!(mark_interrupted_on_startup(&db, t0 + 1_200_000).unwrap(), 1);
        assert_eq!(get_fork(&db, "q-fork").unwrap().unwrap().status, "interrupted");
        assert_eq!(std::fs::read(proj.join("app.rs")).unwrap(), b"fn main() {}\n");

        // 4) External modification to original project triggers conflict on apply (no blind overwrite!).
        std::fs::write(proj.join("app.rs"), b"fn main() { /* user edit */ }\n").unwrap();
        let (applied, diff) = apply_fork(&db, &data_dir, "q-fork", &proj, None, t0 + 1_210_000).unwrap();
        assert!(applied.is_empty());
        assert!(diff.has_conflicts);

        // 5) Switching to B discards isolated copy cleanly without touching main project!
        let switched = discard_or_switch_fork(&db, &data_dir, "q-fork", Some("B"), t0 + 1_220_000).unwrap();
        assert_eq!(switched.status, "switched_to_alt");
        assert_eq!(switched.final_choice.as_deref(), Some("B"));
        assert!(!super::super::store::branch_dir(&data_dir, &branch_id).unwrap().exists());
        assert_eq!(std::fs::read(proj.join("app.rs")).unwrap(), b"fn main() { /* user edit */ }\n");
    }
}
