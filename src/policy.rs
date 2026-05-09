use crate::models::{AgentResult, RiskLevel, SecurityPolicy, Task};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct PolicyDecision {
    pub allowed: bool,
    pub reason: String,
}

pub fn effective_policy(base: Option<SecurityPolicy>, task: &Task) -> SecurityPolicy {
    let mut p = base.unwrap_or_default();
    if task.risk_level == RiskLevel::ReadOnly {
        p.write_allowed = false;
    }
    if task.risk_level.requires_human_preapproval() && task.dispatch_approved_at.is_none() {
        p.require_approval_before_dispatch = true;
    }
    if task.dispatch_approved_at.is_some() {
        p.require_approval_before_dispatch = false;
    }
    p
}

pub fn predispatch(policy: &SecurityPolicy) -> PolicyDecision {
    if policy.require_approval_before_dispatch {
        return PolicyDecision {
            allowed: false,
            reason: "human approval required before dispatch".into(),
        };
    }
    PolicyDecision {
        allowed: true,
        reason: "allowed".into(),
    }
}

pub fn evaluate_result(policy: &SecurityPolicy, result: &AgentResult) -> Vec<String> {
    let mut violations = Vec::new();
    let json_size = serde_json::to_vec(result)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if json_size > policy.max_output_bytes {
        violations.push(format!(
            "structured result exceeds max_output_bytes: {json_size}"
        ));
    }
    for c in &result.commands_run {
        let cmd = c.command.to_lowercase();
        if !policy.allowed_commands.is_empty()
            && !policy
                .allowed_commands
                .iter()
                .any(|a| cmd.starts_with(&a.to_lowercase()))
        {
            violations.push(format!("command not allowed: {}", c.command));
        }
        if policy
            .forbidden_commands
            .iter()
            .any(|f| cmd.contains(&f.to_lowercase()))
        {
            violations.push(format!("forbidden command: {}", c.command));
        }
        if !policy.network_allowed
            && ["curl ", "wget ", "ssh ", "scp ", "nc ", "nmap ", "ping "]
                .iter()
                .any(|n| cmd.contains(n))
        {
            violations.push(format!("network-like command denied: {}", c.command));
        }
    }
    if !policy.write_allowed
        && (!result.files_created.is_empty() || !result.files_modified.is_empty())
    {
        violations.push("write output denied by read-only policy".into());
    }
    let mut paths: Vec<String> = result.files_created.clone();
    paths.extend(result.files_modified.iter().map(|f| f.path.clone()));
    paths.extend(result.artifacts.iter().map(|a| a.path.clone()));
    let allowed: Vec<PathBuf> = policy
        .allowed_paths
        .iter()
        .map(|p| normalize_path(p))
        .collect();
    let forbidden: Vec<PathBuf> = policy
        .forbidden_paths
        .iter()
        .map(|p| normalize_path(p))
        .collect();
    for path in paths {
        let normalized = normalize_path(&path);
        if forbidden.iter().any(|f| normalized.starts_with(f)) {
            violations.push(format!("forbidden path touched: {path}"));
        }
        if !allowed.is_empty() && !allowed.iter().any(|a| normalized.starts_with(a)) {
            violations.push(format!("path outside allowed set: {path}"));
        }
    }
    violations
}

fn normalize_path(path: &str) -> PathBuf {
    let raw = Path::new(path);
    let mut out = PathBuf::new();
    for c in raw.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}
