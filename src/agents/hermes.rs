use super::AgentAdapter;
use crate::models::*;
use anyhow::{Context, Result};
use async_trait::async_trait;
use tokio::process::Command;

pub struct HermesAdapter;

fn build_prompt(unit: &DispatchUnit) -> String {
    format!(
        r#"# Agentic Controller Task

Task ID: {}
Project: {}
Project Root: {}
Worktree Root: {}
Title: {}
Summary: {}
Stage: {}
Risk: {}
Acceptance Criteria:
{}

Prompt:
{}

Return a concise completion summary. Prefer JSON matching this schema when possible:
{{"status":"success","summary":"...","artifacts":[],"files_created":[],"files_modified":[],"commands_run":[],"risks_found":[],"followup_recommendations":[],"review_decision":null,"review_notes":null}}
"#,
        unit.task.id,
        unit.project.name,
        unit.project.root_path,
        unit.worktree_path
            .as_deref()
            .unwrap_or(&unit.project.root_path),
        unit.task.title,
        unit.task.summary,
        unit.task.stage,
        unit.task.risk_level,
        unit.task.acceptance_criteria,
        unit.task.prompt
    )
}

#[async_trait]
impl AgentAdapter for HermesAdapter {
    async fn invoke(&self, unit: &DispatchUnit) -> Result<AgentResult> {
        let prompt = build_prompt(unit);
        let profile = unit.agent.name.to_lowercase();
        let hermes_bin =
            std::env::var("AGENT_CONTROLLER_HERMES_COMMAND").unwrap_or_else(|_| "hermes".into());
        let mut cmd = Command::new(&hermes_bin);
        cmd.arg("--profile").arg(profile).arg("-z").arg(prompt);
        if std::env::var("AGENT_CONTROLLER_HERMES_ACCEPT_HOOKS")
            .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
            .unwrap_or(false)
        {
            cmd.arg("--accept-hooks");
        }
        cmd.current_dir(
            unit.worktree_path
                .as_deref()
                .unwrap_or(&unit.project.root_path),
        );
        cmd.env("HERMES_CONTROLLER_PROJECT_ROOT", &unit.project.root_path);
        if let Some(wt) = &unit.worktree_path {
            cmd.env("HERMES_CONTROLLER_WORKTREE_ROOT", wt);
        }
        cmd.env("HERMES_CONTROLLER_TASK_ID", &unit.task.id);
        // Note: no per-invocation timeout. Real agent work can legitimately run for tens of
        // minutes (long tool chains, large refactors). Stuck-process detection is delegated
        // to the controller's lease expiry + recovery loop — see policy.max_runtime_seconds
        // for the lease window. If a hermes process truly hangs, kill it manually; the
        // controller will recover the task on the next lease-recovery pass.
        let output=cmd.output().await
            .context("failed to launch hermes; ensure hermes is on PATH and the configured hermes_command is executable")?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if !output.status.success() {
            anyhow::bail!("hermes exited with {:?}: {}", output.status.code(), stderr);
        }
        if let Ok(parsed) = serde_json::from_str::<AgentResult>(stdout.trim()) {
            return Ok(parsed);
        }
        let trimmed = stdout.trim();
        if trimmed.is_empty() {
            // Hermes exited 0 but produced no stdout. The agent may have completed only tool
            // calls without emitting a final assistant reply, or the output mode swallowed
            // it. This is NOT a successful task completion — return needs_revision so the
            // orchestrator can re-prompt or escalate.
            return Ok(AgentResult{
                status: "needs_revision".into(),
                summary: "Hermes returned exit 0 but produced no stdout. The agent may have completed only tool calls without a final reply, or its output mode suppressed the response. The session log on disk under the agent's profile may contain the actual work — review and re-prompt as needed.".into(),
                artifacts: vec![],
                files_created: vec![],
                files_modified: vec![],
                commands_run: vec![],
                risks_found: vec![],
                followup_recommendations: vec!["Inspect the agent's session log under ~/.hermes/profiles/<agent>/sessions/ to see the actual final message.".into()],
                review_decision: None,
                review_notes: None,
            });
        }
        Ok(AgentResult::success(trimmed.to_string()))
    }
    async fn health_check(&self, agent: &Agent) -> Result<String> {
        let hermes_bin =
            std::env::var("AGENT_CONTROLLER_HERMES_COMMAND").unwrap_or_else(|_| "hermes".into());
        let output = Command::new(&hermes_bin)
            .arg("--help")
            .output()
            .await
            .with_context(|| format!("failed to invoke {hermes_bin} --help"))?;
        if output.status.success() {
            Ok(format!(
                "hermes adapter available via {} for profile {}",
                hermes_bin,
                agent.name.to_lowercase()
            ))
        } else {
            anyhow::bail!("hermes --help failed")
        }
    }
}
