use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Draft,
    Queued,
    Blocked,
    Leased,
    Running,
    AgentCompleted,
    ReviewQueued,
    UnderReview,
    NeedsRevision,
    HumanReviewRequired,
    Approved,
    Completed,
    Rejected,
    Failed,
    TimedOut,
    Cancelled,
    Superseded,
}
impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Queued => "queued",
            Self::Blocked => "blocked",
            Self::Leased => "leased",
            Self::Running => "running",
            Self::AgentCompleted => "agent_completed",
            Self::ReviewQueued => "review_queued",
            Self::UnderReview => "under_review",
            Self::NeedsRevision => "needs_revision",
            Self::HumanReviewRequired => "human_review_required",
            Self::Approved => "approved",
            Self::Completed => "completed",
            Self::Rejected => "rejected",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
            Self::Superseded => "superseded",
        }
    }
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed
                | Self::Rejected
                | Self::Failed
                | Self::TimedOut
                | Self::Cancelled
                | Self::Superseded
        )
    }
}
impl fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl FromStr for TaskStatus {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "draft" => Self::Draft,
            "queued" => Self::Queued,
            "blocked" => Self::Blocked,
            "leased" => Self::Leased,
            "running" => Self::Running,
            "agent_completed" => Self::AgentCompleted,
            "review_queued" => Self::ReviewQueued,
            "under_review" => Self::UnderReview,
            "needs_revision" => Self::NeedsRevision,
            "human_review_required" => Self::HumanReviewRequired,
            "approved" => Self::Approved,
            "completed" => Self::Completed,
            "rejected" => Self::Rejected,
            "failed" => Self::Failed,
            "timed_out" => Self::TimedOut,
            "cancelled" => Self::Cancelled,
            "superseded" => Self::Superseded,
            _ => anyhow::bail!("unknown task status: {s}"),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Planning,
    ReadOnly,
    Low,
    Medium,
    High,
    Critical,
}
impl RiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planning => "planning",
            Self::ReadOnly => "read_only",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
    pub fn requires_human_preapproval(self) -> bool {
        matches!(self, Self::High | Self::Critical)
    }
}
impl fmt::Display for RiskLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl FromStr for RiskLevel {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "planning" => Self::Planning,
            "read_only" => Self::ReadOnly,
            "low" => Self::Low,
            "medium" => Self::Medium,
            "high" => Self::High,
            "critical" => Self::Critical,
            _ => anyhow::bail!("unknown risk level: {s}"),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub repo_url: Option<String>,
    pub status: String,
    pub default_branch: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Feature {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub summary: Option<String>,
    pub branch_name: Option<String>,
    pub status: String,
    pub merge_status: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub specialty: String,
    pub adapter: String,
    pub command_template: Option<String>,
    pub max_concurrent_tasks: i64,
    pub status: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub project_id: String,
    pub feature_id: Option<String>,
    pub title: String,
    pub summary: String,
    pub prompt: String,
    pub acceptance_criteria: String,
    pub stage: String,
    pub status: TaskStatus,
    pub agent_specialty: String,
    pub assigned_agent_id: Option<String>,
    pub risk_level: RiskLevel,
    pub priority: i64,
    pub attempt_count: i64,
    pub max_attempts: i64,
    pub result_summary: Option<String>,
    pub blocked_reason: Option<String>,
    pub dispatch_approved_at: Option<i64>,
    pub completion_approved_at: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub event_type: String,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub actor: String,
    pub payload_json: String,
    pub created_at: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub project_id: String,
    pub task_id: Option<String>,
    pub risk_level: String,
    pub prompt: String,
    pub decision: Option<String>,
    pub decision_by: Option<String>,
    pub created_at: i64,
    pub decision_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityPolicy {
    pub allowed_paths: Vec<String>,
    pub forbidden_paths: Vec<String>,
    pub allowed_commands: Vec<String>,
    pub forbidden_commands: Vec<String>,
    pub network_allowed: bool,
    pub write_allowed: bool,
    pub max_runtime_seconds: u64,
    pub max_output_bytes: usize,
    pub require_approval_before_dispatch: bool,
    pub sandbox_mode: String,
}
impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            allowed_paths: vec![],
            forbidden_paths: vec![],
            allowed_commands: vec![],
            forbidden_commands: vec![],
            network_allowed: false,
            write_allowed: true,
            max_runtime_seconds: 14400,
            max_output_bytes: 1_048_576,
            require_approval_before_dispatch: false,
            sandbox_mode: "local_guarded".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommandRecord {
    pub command: String,
    pub exit_code: Option<i32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileChange {
    pub path: String,
    pub change_type: String,
    pub lines_added: Option<i64>,
    pub lines_removed: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ArtifactRef {
    pub artifact_type: String,
    pub path: String,
    pub sha256: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentResult {
    pub status: String,
    pub summary: String,
    #[serde(default)]
    pub artifacts: Vec<ArtifactRef>,
    #[serde(default)]
    pub files_created: Vec<String>,
    #[serde(default)]
    pub files_modified: Vec<FileChange>,
    #[serde(default)]
    pub commands_run: Vec<CommandRecord>,
    #[serde(default)]
    pub risks_found: Vec<String>,
    #[serde(default)]
    pub followup_recommendations: Vec<String>,
    #[serde(default)]
    pub review_decision: Option<String>,
    #[serde(default)]
    pub review_notes: Option<String>,
}
impl AgentResult {
    pub fn success(summary: impl Into<String>) -> Self {
        Self {
            status: "success".into(),
            summary: summary.into(),
            artifacts: vec![],
            files_created: vec![],
            files_modified: vec![],
            commands_run: vec![],
            risks_found: vec![],
            followup_recommendations: vec![],
            review_decision: None,
            review_notes: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DispatchUnit {
    pub task: Task,
    pub agent: Agent,
    pub project: Project,
    pub policy: SecurityPolicy,
    pub attempt_id: String,
    /// If set, the agent should `current_dir` into this worktree path instead of
    /// the project root. Populated by the dispatcher when worktree isolation is
    /// enabled for the project.
    pub worktree_path: Option<String>,
}

pub fn now_ts() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
pub fn new_id(prefix: &str) -> String {
    format!("{}-{}", prefix, uuid::Uuid::new_v4())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControllerCommand {
    pub id: String,
    pub command_type: String,
    pub payload_json: String,
    pub status: String,
    pub requested_by: String,
    pub claimed_by: Option<String>,
    pub created_at: i64,
    pub claimed_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub result_json: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTaskCommandPayload {
    pub project: String,
    pub feature: Option<String>,
    pub title: String,
    pub summary: String,
    pub specialty: String,
    pub risk: String,
    pub prompt: String,
    pub acceptance_criteria: Option<String>,
    pub stage: Option<String>,
    pub priority: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateFeatureCommandPayload {
    pub project: String,
    pub name: String,
    pub summary: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterAgentCommandPayload {
    pub name: String,
    pub specialty: String,
    pub adapter: String,
    pub command_template: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecideApprovalCommandPayload {
    pub approval_id: String,
    pub decision: String,
    pub by: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRefCommandPayload {
    pub project: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelTaskCommandPayload {
    pub task: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddDependencyCommandPayload {
    pub task: String,
    pub depends_on: String,
    pub dependency_type: Option<String>,
}

/// A row from `git_refs` representing a controller-owned worktree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreeRef {
    pub id: String,
    pub project_id: String,
    pub feature_id: Option<String>,
    pub task_id: Option<String>,
    pub branch_name: String,
    pub worktree_path: Option<String>,
    pub base_ref: Option<String>,
    pub base_commit: Option<String>,
    pub head_commit: Option<String>,
    pub status: String,
}
