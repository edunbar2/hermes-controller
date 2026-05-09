use super::AgentAdapter;
use crate::models::*;
use anyhow::{Context, Result};
use async_trait::async_trait;
use tokio::{
    process::Command,
    time::{timeout, Duration},
};

pub struct ProcessAdapter;

fn render_template(tpl: &str, unit: &DispatchUnit) -> String {
    tpl.replace("{agent}", &unit.agent.name)
        .replace("{task_id}", &unit.task.id)
        .replace("{project_root}", &unit.project.root_path)
        .replace(
            "{worktree_path}",
            unit.worktree_path
                .as_deref()
                .unwrap_or(&unit.project.root_path),
        )
        .replace("{prompt}", &unit.task.prompt)
}

#[async_trait]
impl AgentAdapter for ProcessAdapter {
    async fn invoke(&self, unit: &DispatchUnit) -> Result<AgentResult> {
        let tpl = unit
            .agent
            .command_template
            .as_deref()
            .context("process adapter requires command_template")?;
        let rendered = render_template(tpl, unit);
        let output = timeout(
            Duration::from_secs(unit.policy.max_runtime_seconds),
            Command::new("sh")
                .arg("-lc")
                .arg(&rendered)
                .current_dir(
                    unit.worktree_path
                        .as_deref()
                        .unwrap_or(&unit.project.root_path),
                )
                .output(),
        )
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "process adapter timed out after {}s",
                unit.policy.max_runtime_seconds
            )
        })??;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if !output.status.success() {
            anyhow::bail!("process exited with {:?}: {}", output.status.code(), stderr);
        }
        if let Ok(parsed) = serde_json::from_str::<AgentResult>(stdout.trim()) {
            return Ok(parsed);
        }
        Ok(AgentResult::success(stdout.trim().to_string()))
    }
    async fn health_check(&self, agent: &Agent) -> Result<String> {
        Ok(format!(
            "process adapter configured for {}; template present={}",
            agent.name,
            agent.command_template.is_some()
        ))
    }
}
