use super::AgentAdapter;
use crate::models::*;
use anyhow::Result;
use async_trait::async_trait;

pub struct MockAdapter;
#[async_trait]
impl AgentAdapter for MockAdapter {
    async fn invoke(&self, unit: &DispatchUnit) -> Result<AgentResult> {
        if unit.task.agent_specialty == "orchestrator" && unit.task.stage == "review" {
            return Ok(AgentResult {
                status: "success".into(),
                summary: format!("Mock review approved task '{}'", unit.task.title),
                artifacts: vec![],
                files_created: vec![],
                files_modified: vec![],
                commands_run: vec![],
                risks_found: vec![],
                followup_recommendations: vec![],
                review_decision: Some("approved".into()),
                review_notes: Some("mock review approved".into()),
            });
        }
        Ok(AgentResult {
            status: "success".into(),
            summary: format!(
                "Mock agent '{}' completed task '{}'",
                unit.agent.name, unit.task.title
            ),
            artifacts: vec![ArtifactRef {
                artifact_type: "mock_result".into(),
                path: format!(
                    "{}/.agent-controller/mock/{}.json",
                    unit.project.root_path, unit.task.id
                ),
                sha256: None,
            }],
            files_created: vec![],
            files_modified: vec![],
            commands_run: vec![],
            risks_found: vec![],
            followup_recommendations: vec![],
            review_decision: None,
            review_notes: None,
        })
    }
    async fn health_check(&self, agent: &Agent) -> Result<String> {
        Ok(format!("mock adapter healthy for {}", agent.name))
    }
}
