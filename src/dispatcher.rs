use crate::{agents::adapter_for, commands, db::Database, git_ops, models::*, policy};
use anyhow::Result;
use std::path::Path;

fn capture_worktree_artifacts(
    db: &Database,
    unit: &DispatchUnit,
    run_dir: &str,
    result: &mut AgentResult,
) -> Result<()> {
    let Some(wt) = unit.worktree_path.as_deref() else {
        return Ok(());
    };
    let Some(row) = db.get_worktree_ref_for_task(&unit.task.id)? else {
        return Ok(());
    };
    let base = row.base_ref.as_deref().unwrap_or("HEAD");
    let wt_path = std::path::Path::new(wt);
    let diff = git_ops::worktree_diff(wt_path, base)?;
    let stat = git_ops::worktree_diff_stat(wt_path, base)?;
    let diff_path = format!("{run_dir}/agent.diff");
    let stat_path = format!("{run_dir}/agent.diffstat");
    std::fs::write(&diff_path, diff)?;
    std::fs::write(&stat_path, stat)?;
    result.artifacts.push(ArtifactRef {
        artifact_type: "git_diff".into(),
        path: diff_path,
        sha256: None,
    });
    result.artifacts.push(ArtifactRef {
        artifact_type: "git_diff_stat".into(),
        path: stat_path,
        sha256: None,
    });
    for path in git_ops::worktree_changed_files(wt_path, base)? {
        if !result.files_modified.iter().any(|f| f.path == path) {
            result.files_modified.push(FileChange {
                path,
                change_type: "modified".into(),
                lines_added: None,
                lines_removed: None,
            });
        }
    }
    let head = git_ops::rev_parse(wt_path, "HEAD");
    db.update_worktree_ref(&row.id, head.as_deref(), None)?;
    Ok(())
}

pub async fn run_once(db_path: &Path, controller_id: &str) -> Result<bool> {
    let processed_commands = commands::process_pending(db_path, controller_id, 25)?;
    if processed_commands > 0 {
        return Ok(true);
    }
    let db = Database::open(db_path)?;
    db.init_schema()?;
    if let Some(unit) = db.lease_next(controller_id)? {
        let run_dir = std::env::var("AGENT_CONTROLLER_RUN_ROOT")
            .map(|root| {
                format!(
                    "{}/{}/{}",
                    root.trim_end_matches('/'),
                    unit.task.id,
                    unit.attempt_id
                )
            })
            .unwrap_or_else(|_| {
                let state_dir = db_path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."));
                format!(
                    "{}/runs/{}/{}",
                    state_dir.display(),
                    unit.task.id,
                    unit.attempt_id
                )
            });
        std::fs::create_dir_all(&run_dir).ok();
        std::fs::write(format!("{run_dir}/prompt.md"), &unit.task.prompt).ok();
        db.mark_running(&unit.task.id, &unit.attempt_id)?;
        let adapter = adapter_for(&unit.agent);
        match adapter.invoke(&unit).await {
            Ok(mut result) => {
                if let Err(e) = capture_worktree_artifacts(&db, &unit, &run_dir, &mut result) {
                    db.fail_attempt(
                        &unit,
                        TaskStatus::Failed,
                        &format!("worktree diff capture failed: {e}"),
                    )?;
                    return Ok(true);
                }
                std::fs::write(
                    format!("{run_dir}/result.json"),
                    serde_json::to_string_pretty(&result)?,
                )
                .ok();
                let violations = policy::evaluate_result(&unit.policy, &result);
                if violations.is_empty() {
                    db.complete_attempt(&unit, &result)?;
                } else {
                    db.fail_attempt(
                        &unit,
                        TaskStatus::Failed,
                        &format!("policy violations: {}", violations.join("; ")),
                    )?;
                }
            }
            Err(e) => {
                let msg = e.to_string();
                let status = if msg.contains("timed out") {
                    TaskStatus::TimedOut
                } else {
                    TaskStatus::Failed
                };
                std::fs::write(format!("{run_dir}/error.log"), &msg).ok();
                db.fail_attempt(&unit, status, &msg)?;
            }
        }
        Ok(true)
    } else {
        Ok(false)
    }
}

pub async fn run_loop(db_path: &Path, controller_id: &str, interval_secs: u64) -> Result<()> {
    loop {
        let did_work = run_once(db_path, controller_id).await?;
        if !did_work {
            tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
        }
    }
}
