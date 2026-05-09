use crate::db::Database;
use crate::models::*;
use anyhow::{anyhow, Result};
use std::path::Path;
use std::str::FromStr;

pub fn process_pending(db_path: &Path, processor_id: &str, limit: usize) -> Result<usize> {
    let mut processed = 0usize;
    loop {
        if processed >= limit {
            break;
        }
        let db = Database::open(db_path)?;
        db.init_schema()?;
        let Some(cmd) = db.claim_next_command(processor_id)? else {
            break;
        };
        db.mark_command_running(&cmd.id, processor_id)?;
        let outcome = process_one(&db, &cmd);
        match outcome {
            Ok(value) => db.complete_command(&cmd.id, &value, processor_id)?,
            Err(e) => db.fail_command(&cmd.id, &e.to_string(), processor_id)?,
        }
        processed += 1;
    }
    Ok(processed)
}

pub fn process_one(db: &Database, cmd: &ControllerCommand) -> Result<serde_json::Value> {
    match cmd.command_type.as_str() {
        "task.create" => {
            let p: CreateTaskCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            let risk = RiskLevel::from_str(&p.risk)?;
            let task = db.create_task(
                &p.project,
                p.feature.as_deref(),
                &p.title,
                &p.summary,
                &p.specialty,
                risk,
                &p.prompt,
                p.acceptance_criteria
                    .as_deref()
                    .unwrap_or("Complete the task and return a structured result."),
                p.stage.as_deref().unwrap_or("implementation"),
                p.priority.unwrap_or(0),
            )?;
            Ok(serde_json::json!({"task_id":task.id,"status":task.status.as_str()}))
        }
        "feature.create" => {
            let p: CreateFeatureCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            let feature = db.create_feature(
                &p.project,
                &p.name,
                p.summary.as_deref(),
                p.branch.as_deref(),
            )?;
            Ok(serde_json::json!({"feature_id":feature.id,"status":feature.status}))
        }
        "agent.register" => {
            let p: RegisterAgentCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            let agent = db.register_agent(
                &p.name,
                &p.specialty,
                &p.adapter,
                p.command_template.as_deref(),
                &p.capabilities,
            )?;
            Ok(serde_json::json!({"agent_id":agent.id,"name":agent.name}))
        }
        "approval.decide" => {
            let p: DecideApprovalCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            db.decide_approval(
                &p.approval_id,
                &p.decision,
                p.by.as_deref().unwrap_or(&cmd.requested_by),
                p.note.as_deref(),
            )?;
            Ok(serde_json::json!({"approval_id":p.approval_id,"decision":p.decision}))
        }
        "project.pause" => {
            let p: ProjectRefCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            db.pause_project(&p.project)?;
            Ok(serde_json::json!({"project":p.project,"status":"paused"}))
        }
        "project.resume" => {
            let p: ProjectRefCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            db.resume_project(&p.project)?;
            Ok(serde_json::json!({"project":p.project,"status":"active"}))
        }
        "task.cancel" => {
            let p: CancelTaskCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            db.cancel_task(&p.task)?;
            Ok(serde_json::json!({"task_id":p.task,"status":"cancelled"}))
        }
        "dependency.add" => {
            let p: AddDependencyCommandPayload = serde_json::from_str(&cmd.payload_json)?;
            db.add_dependency(
                &p.task,
                &p.depends_on,
                p.dependency_type.as_deref().unwrap_or("blocks"),
            )?;
            Ok(serde_json::json!({"task_id":p.task,"depends_on":p.depends_on}))
        }
        other => Err(anyhow!("unsupported controller command_type: {other}")),
    }
}
