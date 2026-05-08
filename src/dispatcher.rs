use crate::{agents::adapter_for, commands, db::Database, models::*, policy};
use anyhow::{Context, Result};
use std::path::Path;
use std::process::Command as StdCommand;

/// If `project.root_path` is inside a git repository, create a worktree at
/// `<run_dir>/worktree` branched from the project's current default branch.
/// Returns `Some(worktree_path)` on success, `None` if worktrees are not
/// applicable (not a git repo, git missing, etc.).
fn create_worktree_if_needed(project: &Project, run_dir: &str) -> Option<String> {
    let root = std::path::Path::new(&project.root_path);
    // Check: is this a git repo?
    if !root.join(".git").exists() && !root.join(".git").is_symlink() {
        tracing::info!(project=%project.name, "not a git repo, skipping worktree");
        return None;
    }
    // Detect the current branch (base for the worktree)
    let branch_output = match StdCommand::new("git")
        .args(["-C", &project.root_path, "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Ok(o) => {
            tracing::warn!(project=%project.name, stderr=?String::from_utf8_lossy(&o.stderr), "git rev-parse HEAD failed");
            return None;
        }
        Err(e) => {
            tracing::warn!(project=%project.name, error=?e, "git not available");
            return None;
        }
    };
    if branch_output.is_empty() || branch_output == "HEAD" {
        tracing::warn!(project=%project.name, "detached HEAD or unborn branch, skipping worktree");
        return None;
    }
    let worktree_path = format!("{}/worktree", run_dir.trim_end_matches('/'));
    // Create the worktree. Use `--detach` if we don't want a named branch,
    // but creating a named branch is nicer for inspection.
    let branch_name = format!("agent/{}/{}", &project.name, &branch_output);
    let status = match StdCommand::new("git")
        .args([
            "-C", &project.root_path,
            "worktree", "add",
            "-b", &branch_name,
            &worktree_path,
            &branch_output,
        ])
        .status()
    {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(project=%project.name, error=?e, "git worktree add failed to spawn");
            return None;
        }
    };
    if !status.success() {
        // Try without -b (branch may already exist from a prior attempt)
        let status2 = StdCommand::new("git")
            .args(["-C", &project.root_path, "worktree", "add", &worktree_path, &branch_output])
            .status();
        match status2 {
            Ok(s) if s.success() => {
                tracing::info!(path=%worktree_path, "worktree created (existing branch)");
                return Some(worktree_path);
            }
            Ok(s) => {
                tracing::warn!(project=%project.name, status=?s, "git worktree add failed");
                return None;
            }
            Err(e) => {
                tracing::warn!(project=%project.name, error=?e, "git worktree add retry failed");
                return None;
            }
        }
    }
    tracing::info!(path=%worktree_path, branch=%branch_name, "worktree created");
    Some(worktree_path)
}

pub async fn run_once(db_path:&Path, controller_id:&str)->Result<bool>{
    let processed_commands=commands::process_pending(db_path,controller_id,25)?;
    if processed_commands>0 { return Ok(true); }
    let db=Database::open(db_path)?;
    db.init_schema()?;
    if let Some(unit)=db.lease_next(controller_id)? {
        let run_dir=std::env::var("AGENT_CONTROLLER_RUN_ROOT")
            .map(|root| format!("{}/{}/{}", root.trim_end_matches('/'), unit.task.id, unit.attempt_id))
            .unwrap_or_else(|_| format!("{}/.agent-controller/runs/{}/{}", unit.project.root_path, unit.task.id, unit.attempt_id));
        std::fs::create_dir_all(&run_dir).ok();
        std::fs::write(format!("{run_dir}/prompt.md"), &unit.task.prompt).ok();
        db.mark_running(&unit.task.id,&unit.attempt_id)?;
        let adapter=adapter_for(&unit.agent);
        match adapter.invoke(&unit).await {
            Ok(result)=>{
                std::fs::write(format!("{run_dir}/result.json"), serde_json::to_string_pretty(&result)?).ok();
                let violations=policy::evaluate_result(&unit.policy,&result);
                if violations.is_empty(){ db.complete_attempt(&unit,&result)?; }
                else { db.fail_attempt(&unit,TaskStatus::Failed,&format!("policy violations: {}", violations.join("; ")))?; }
            }
            Err(e)=>{
                let msg=e.to_string();
                let status=if msg.contains("timed out") { TaskStatus::TimedOut } else { TaskStatus::Failed };
                std::fs::write(format!("{run_dir}/error.log"), &msg).ok();
                db.fail_attempt(&unit,status,&msg)?;
            }
        }
        Ok(true)
    } else { Ok(false) }
}

pub async fn run_loop(db_path:&Path, controller_id:&str, interval_secs:u64)->Result<()> {
    loop {
        let did_work=run_once(db_path,controller_id).await?;
        if !did_work { tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await; }
    }
}
