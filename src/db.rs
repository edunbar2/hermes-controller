use crate::git_ops;
use crate::models::*;
use crate::workflow::validate_transition;
use anyhow::{anyhow, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

const SCHEMA: &str = include_str!("../migrations/0001_schema.sql");

pub struct Database {
    path: std::path::PathBuf,
    conn: Connection,
}
impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let p = path.as_ref().to_path_buf();
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(&p).with_context(|| format!("open sqlite {}", p.display()))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let db = Self { path: p, conn };
        if db.table_exists("tasks")? {
            db.ensure_schema_upgrades()?;
        }
        Ok(db)
    }
    fn table_exists(&self, table: &str) -> Result<bool> {
        let exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?",
            [table],
            |r| r.get(0),
        )?;
        Ok(exists > 0)
    }
    pub fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(SCHEMA)?;
        self.ensure_schema_upgrades()?;
        Ok(())
    }
    fn ensure_schema_upgrades(&self) -> Result<()> {
        // tasks columns
        let cols: Vec<String> = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(tasks)")?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        if !cols.iter().any(|c| c == "dispatch_approved_at") {
            self.conn.execute(
                "ALTER TABLE tasks ADD COLUMN dispatch_approved_at INTEGER",
                [],
            )?;
        }
        if !cols.iter().any(|c| c == "completion_approved_at") {
            self.conn.execute(
                "ALTER TABLE tasks ADD COLUMN completion_approved_at INTEGER",
                [],
            )?;
        }
        // git_refs columns (M1: worktree pipeline)
        let gr_cols: Vec<String> = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(git_refs)")?;
            let v = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            v
        };
        if !gr_cols.is_empty() && !gr_cols.iter().any(|c| c == "task_id") {
            self.conn.execute(
                "ALTER TABLE git_refs ADD COLUMN task_id TEXT REFERENCES tasks(id)",
                [],
            )?;
        }
        if !gr_cols.is_empty() && !gr_cols.iter().any(|c| c == "worktree_path") {
            self.conn
                .execute("ALTER TABLE git_refs ADD COLUMN worktree_path TEXT", [])?;
        }
        if !gr_cols.is_empty() && !gr_cols.iter().any(|c| c == "base_ref") {
            self.conn
                .execute("ALTER TABLE git_refs ADD COLUMN base_ref TEXT", [])?;
        }
        if !gr_cols.is_empty() && !gr_cols.iter().any(|c| c == "base_commit") {
            self.conn
                .execute("ALTER TABLE git_refs ADD COLUMN base_commit TEXT", [])?;
        }
        self.conn
            .execute(
                "CREATE INDEX IF NOT EXISTS idx_git_refs_task ON git_refs(task_id)",
                [],
            )
            .ok();
        self.conn
            .execute(
                "CREATE INDEX IF NOT EXISTS idx_git_refs_status ON git_refs(status)",
                [],
            )
            .ok();
        Ok(())
    }
    pub fn check(&self) -> Result<String> {
        self.conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(Into::into)
    }
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        std::fs::copy(&self.path, dest)?;
        Ok(())
    }
    pub fn event(
        &self,
        event_type: &str,
        aggregate_type: &str,
        aggregate_id: &str,
        actor: &str,
        payload: serde_json::Value,
    ) -> Result<()> {
        self.conn.execute("INSERT INTO events(event_type,aggregate_type,aggregate_id,actor,payload_json,created_at) VALUES(?,?,?,?,?,?)", params![event_type,aggregate_type,aggregate_id,actor,payload.to_string(),now_ts()])?;
        Ok(())
    }
    pub fn create_project(
        &self,
        name: &str,
        root: &str,
        repo_url: Option<&str>,
    ) -> Result<Project> {
        let id = new_id("project");
        let ts = now_ts();
        self.conn.execute("INSERT INTO projects(id,name,root_path,repo_url,status,default_branch,created_at,updated_at) VALUES(?,?,?,?, 'active','main',?,?)", params![id,name,root,repo_url,ts,ts])?;
        self.event(
            "project.created",
            "project",
            &id,
            "user",
            serde_json::json!({"name":name,"root":root}),
        )?;
        self.get_project_by_id(&id)
    }
    pub fn get_project_by_name_or_id(&self, key: &str) -> Result<Project> {
        if let Some(project) = self.conn.query_row(
            "SELECT id,name,root_path,repo_url,status,default_branch FROM projects WHERE id=? OR name=? LIMIT 1",
            params![key,key],
            project_row,
        ).optional()? {
            Ok(project)
        } else {
            Err(anyhow!("project not found: '{key}'. Run `agent-controller list-projects` against the same --db path/current directory, or create it with `agent-controller create-project --name '{key}' --root <path>`"))
        }
    }
    pub fn get_project_by_id(&self, id: &str) -> Result<Project> {
        self.conn
            .query_row(
                "SELECT id,name,root_path,repo_url,status,default_branch FROM projects WHERE id=?",
                [id],
                project_row,
            )
            .optional()?
            .ok_or_else(|| anyhow!("project id not found: {id}"))
    }
    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let mut s = self.conn.prepare(
            "SELECT id,name,root_path,repo_url,status,default_branch FROM projects ORDER BY name",
        )?;
        let rows = s
            .query_map([], project_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn set_project_status(&self, project: &str, status: &str) -> Result<()> {
        let p = self.get_project_by_name_or_id(project)?;
        self.conn.execute(
            "UPDATE projects SET status=?, updated_at=? WHERE id=?",
            params![status, now_ts(), p.id],
        )?;
        self.event(
            "project.status_changed",
            "project",
            &p.id,
            "user",
            serde_json::json!({"status":status}),
        )
    }

    pub fn create_feature(
        &self,
        project: &str,
        name: &str,
        summary: Option<&str>,
        branch: Option<&str>,
    ) -> Result<Feature> {
        let p = self.get_project_by_name_or_id(project)?;
        let id = new_id("feature");
        let ts = now_ts();
        self.conn.execute("INSERT INTO features(id,project_id,name,summary,branch_name,status,merge_status,created_at,updated_at) VALUES(?,?,?,?,?,'planned','not_ready',?,?)", params![id,p.id,name,summary,branch,ts,ts])?;
        self.event(
            "feature.created",
            "feature",
            &id,
            "user",
            serde_json::json!({"project":p.name,"name":name}),
        )?;
        self.get_feature(&id)
    }
    pub fn get_feature_by_name_or_id(&self, project_id: &str, key: &str) -> Result<Feature> {
        self.get_feature(key).or_else(|_| self.conn.query_row("SELECT id,project_id,name,summary,branch_name,status,merge_status FROM features WHERE project_id=? AND name=?", params![project_id,key], feature_row).map_err(Into::into))
    }
    pub fn get_feature(&self, id: &str) -> Result<Feature> {
        self.conn.query_row("SELECT id,project_id,name,summary,branch_name,status,merge_status FROM features WHERE id=?", [id], feature_row).map_err(Into::into)
    }
    pub fn list_features(&self, project: Option<&str>) -> Result<Vec<Feature>> {
        let mut out = Vec::new();
        if let Some(p) = project {
            let p = self.get_project_by_name_or_id(p)?;
            let mut s=self.conn.prepare("SELECT id,project_id,name,summary,branch_name,status,merge_status FROM features WHERE project_id=? ORDER BY name")?;
            for r in s.query_map([p.id], feature_row)? {
                out.push(r?);
            }
        } else {
            let mut s=self.conn.prepare("SELECT id,project_id,name,summary,branch_name,status,merge_status FROM features ORDER BY name")?;
            for r in s.query_map([], feature_row)? {
                out.push(r?);
            }
        }
        Ok(out)
    }
    pub fn update_feature_status(&self, feature: &str, status: &str) -> Result<()> {
        let f = self.get_feature(feature)?;
        self.conn.execute(
            "UPDATE features SET status=?, updated_at=? WHERE id=?",
            params![status, now_ts(), f.id],
        )?;
        self.event(
            "feature.status_changed",
            "feature",
            &f.id,
            "user",
            serde_json::json!({"status":status}),
        )
    }

    pub fn register_agent(
        &self,
        name: &str,
        specialty: &str,
        adapter: &str,
        command_template: Option<&str>,
        capabilities: &[String],
    ) -> Result<Agent> {
        let id = new_id("agent");
        let ts = now_ts();
        self.conn.execute("INSERT INTO agents(id,name,specialty,adapter,command_template,status,max_concurrent_tasks,created_at,updated_at) VALUES(?,?,?,?,?,'available',1,?,?)", params![id,name,specialty,adapter,command_template,ts,ts])?;
        for cap in capabilities {
            self.conn.execute(
                "INSERT INTO agent_capabilities(agent_id,capability) VALUES(?,?)",
                params![id, cap],
            )?;
        }
        self.event(
            "agent.registered",
            "agent",
            &id,
            "user",
            serde_json::json!({"name":name,"adapter":adapter}),
        )?;
        self.get_agent(&id)
    }
    pub fn get_agent(&self, id: &str) -> Result<Agent> {
        self.conn.query_row("SELECT id,name,specialty,adapter,command_template,max_concurrent_tasks,status FROM agents WHERE id=?",[id],agent_row).map_err(Into::into)
    }
    pub fn find_agent_for_specialty(&self, specialty: &str) -> Result<Agent> {
        self.find_available_agent_for_specialty(specialty)
    }
    pub fn find_available_agent_for_specialty(&self, specialty: &str) -> Result<Agent> {
        let mut s=self.conn.prepare(
            "SELECT a.id,a.name,a.specialty,a.adapter,a.command_template,a.max_concurrent_tasks,a.status              FROM agents a              WHERE a.specialty=? AND a.status!='disabled'                AND (SELECT COUNT(*) FROM tasks t WHERE t.assigned_agent_id=a.id AND t.status IN ('leased','running')) < a.max_concurrent_tasks              ORDER BY a.name LIMIT 1"
        )?;
        s.query_row([specialty], agent_row).map_err(Into::into)
    }
    pub fn active_task_count_for_agent(&self, agent_id: &str) -> Result<i64> {
        self.conn.query_row("SELECT COUNT(*) FROM tasks WHERE assigned_agent_id=? AND status IN ('leased','running')", [agent_id], |r| r.get(0)).map_err(Into::into)
    }
    pub fn list_agents(&self) -> Result<Vec<Agent>> {
        let mut s=self.conn.prepare("SELECT id,name,specialty,adapter,command_template,max_concurrent_tasks,status FROM agents ORDER BY specialty,name")?;
        let rows = s
            .query_map([], agent_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn create_task(
        &self,
        project: &str,
        feature: Option<&str>,
        title: &str,
        summary: &str,
        specialty: &str,
        risk: RiskLevel,
        prompt: &str,
        acceptance: &str,
        stage: &str,
        priority: i64,
    ) -> Result<Task> {
        let p = self.get_project_by_name_or_id(project)?;
        let fid = match feature {
            Some(f) => Some(self.get_feature_by_name_or_id(&p.id, f)?.id),
            None => None,
        };
        let id = new_id("task");
        let ts = now_ts();
        self.conn.execute("INSERT INTO tasks(id,project_id,feature_id,title,summary,prompt,acceptance_criteria,stage,status,agent_specialty,risk_level,priority,requires_review,requires_human_approval,attempt_count,max_attempts,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?, 'queued',?,?,?,?,?,0,3,?,?)", params![id,p.id,fid,title,summary,prompt,acceptance,stage,specialty,risk.as_str(),priority,1i64, if risk.requires_human_preapproval(){1i64}else{0i64},ts,ts])?;
        self.event(
            "task.created",
            "task",
            &id,
            "user",
            serde_json::json!({"title":title,"risk":risk.as_str()}),
        )?;
        self.get_task(&id)
    }
    pub fn get_task(&self, id: &str) -> Result<Task> {
        self.conn.query_row("SELECT id,project_id,feature_id,title,summary,prompt,acceptance_criteria,stage,status,agent_specialty,assigned_agent_id,risk_level,priority,attempt_count,max_attempts,result_summary,blocked_reason,dispatch_approved_at,completion_approved_at FROM tasks WHERE id=?",[id],task_row).optional()?.ok_or_else(|| anyhow!("task id not found after lookup: {id}"))
    }
    pub fn list_tasks(&self) -> Result<Vec<Task>> {
        let mut s=self.conn.prepare("SELECT id,project_id,feature_id,title,summary,prompt,acceptance_criteria,stage,status,agent_specialty,assigned_agent_id,risk_level,priority,attempt_count,max_attempts,result_summary,blocked_reason,dispatch_approved_at,completion_approved_at FROM tasks ORDER BY created_at")?;
        let rows = s
            .query_map([], task_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn transition_task(
        &self,
        id: &str,
        to: TaskStatus,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<()> {
        let t = self.get_task(id)?;
        if !validate_transition(t.status, to) {
            return Err(anyhow!(
                "invalid transition {} -> {} for task {}",
                t.status,
                to,
                id
            ));
        }
        self.conn.execute(
            "UPDATE tasks SET status=?, blocked_reason=?, updated_at=? WHERE id=?",
            params![to.as_str(), reason, now_ts(), id],
        )?;
        self.event(
            "task.status_changed",
            "task",
            id,
            actor,
            serde_json::json!({"from":t.status.as_str(),"to":to.as_str(),"reason":reason}),
        )
    }
    pub fn cancel_task(&self, id: &str) -> Result<()> {
        self.transition_task(id, TaskStatus::Cancelled, "user", Some("cancelled by user"))
    }
    pub fn retry_task(&self, id: &str, reason: Option<&str>) -> Result<()> {
        let t = self.get_task(id)?;
        if !matches!(
            t.status,
            TaskStatus::Failed | TaskStatus::TimedOut | TaskStatus::NeedsRevision
        ) {
            return Err(anyhow!(
                "task {} is not retryable from status {}",
                id,
                t.status
            ));
        }
        if t.attempt_count >= t.max_attempts {
            return Err(anyhow!(
                "task {} has exhausted attempts ({}/{})",
                id,
                t.attempt_count,
                t.max_attempts
            ));
        }
        self.conn.execute("UPDATE tasks SET status='queued', assigned_agent_id=NULL, leased_by=NULL, lease_expires_at=NULL, blocked_reason=?, updated_at=? WHERE id=?", params![reason, now_ts(), id])?;
        self.event(
            "task.retry_queued",
            "task",
            id,
            "user",
            serde_json::json!({"reason":reason}),
        )
    }
    pub fn add_dependency(&self, task: &str, depends_on: &str, dep_type: &str) -> Result<()> {
        self.conn.execute("INSERT INTO task_dependencies(task_id,depends_on_task_id,dependency_type) VALUES(?,?,?)", params![task,depends_on,dep_type])?;
        Ok(())
    }
    pub fn dependencies_met(&self, task_id: &str) -> Result<bool> {
        let n:i64=self.conn.query_row("SELECT COUNT(*) FROM task_dependencies td JOIN tasks t ON t.id=td.depends_on_task_id WHERE td.task_id=? AND t.status!='completed'", [task_id], |r|r.get(0))?;
        Ok(n == 0)
    }

    pub fn get_policy_for_task(&self, task: &Task) -> Result<SecurityPolicy> {
        let project_json: Option<String> = self
            .conn
            .query_row(
                "SELECT policy_json FROM project_policies WHERE project_id=?",
                [&task.project_id],
                |r| r.get(0),
            )
            .optional()?;
        let task_json: Option<String> = self
            .conn
            .query_row(
                "SELECT policy_json FROM task_policies WHERE task_id=?",
                [&task.id],
                |r| r.get(0),
            )
            .optional()?;
        let mut p: SecurityPolicy = project_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        if let Some(tj) = task_json {
            p = serde_json::from_str(&tj)?;
        }
        Ok(crate::policy::effective_policy(Some(p), task))
    }

    fn state_dir(&self) -> std::path::PathBuf {
        self.path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."))
    }

    fn writes_project_files(task: &Task) -> bool {
        matches!(
            task.agent_specialty.as_str(),
            "coder" | "hermes_coder" | "developer" | "infrastructure"
        )
    }

    fn slug(s: &str) -> String {
        let mut out = String::new();
        for ch in s.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
            } else if !out.ends_with('-') {
                out.push('-');
            }
        }
        out.trim_matches('-').to_string()
    }

    fn feature_branch_for(&self, feature: &Feature) -> String {
        feature
            .branch_name
            .clone()
            .unwrap_or_else(|| format!("feature/{}", Self::slug(&feature.name)))
    }

    fn set_feature_branch_started(&self, feature: &Feature, branch: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE features SET branch_name=?, status='active', merge_status='in_progress', updated_at=? WHERE id=?",
            params![branch, now_ts(), feature.id],
        )?;
        self.event(
            "feature.branch_ready",
            "feature",
            &feature.id,
            "controller",
            serde_json::json!({"branch":branch}),
        )
    }

    fn prepare_worktree_for_dispatch(
        &self,
        task: &Task,
        project: &Project,
    ) -> Result<Option<String>> {
        if !Self::writes_project_files(task) {
            return Ok(None);
        }
        let repo = std::path::Path::new(&project.root_path);
        if !git_ops::is_git_repo(repo) {
            return Ok(None);
        }
        if let Some(existing) = self.get_worktree_ref_for_task(&task.id)? {
            if existing.status == "active" {
                return Ok(existing.worktree_path);
            }
        }
        let feature_id = task.feature_id.as_deref().ok_or_else(|| anyhow!("coder task {} targets a git repo but has no feature_id; refusing unisolated dispatch", task.id))?;
        let feature = self.get_feature(feature_id)?;
        let feature_branch = self.feature_branch_for(&feature);
        let repo_lock = git_ops::lock_for_repo(repo);
        let _repo_guard = repo_lock.lock().expect("worktree repo lock poisoned");
        git_ops::ensure_branch(repo, &feature_branch, &project.default_branch)?;
        self.set_feature_branch_started(&feature, &feature_branch)?;
        let branch = format!("task/{}", task.id);
        let state_dir =
            std::fs::canonicalize(self.state_dir()).unwrap_or_else(|_| self.state_dir());
        let wt_path = git_ops::worktree_path_for_task(&state_dir, &task.id);
        let created = git_ops::add_worktree(repo, &wt_path, &branch, &feature_branch)?;
        let wt_str = created.path.to_string_lossy().to_string();
        self.create_worktree_ref(
            &project.id,
            Some(feature_id),
            &task.id,
            &created.branch,
            &wt_str,
            &created.base_ref,
            &created.base_commit,
        )?;
        Ok(Some(wt_str))
    }
    pub fn set_project_policy(&self, project: &str, policy: &SecurityPolicy) -> Result<()> {
        let p = self.get_project_by_name_or_id(project)?;
        self.conn.execute("INSERT INTO project_policies(project_id,policy_json,updated_at) VALUES(?,?,?) ON CONFLICT(project_id) DO UPDATE SET policy_json=excluded.policy_json, updated_at=excluded.updated_at", params![p.id,serde_json::to_string(policy)?,now_ts()])?;
        self.event(
            "policy.project_set",
            "project",
            &p.id,
            "user",
            serde_json::to_value(policy)?,
        )
    }
    pub fn set_task_policy(&self, task: &str, policy: &SecurityPolicy) -> Result<()> {
        self.conn.execute("INSERT INTO task_policies(task_id,policy_json,updated_at) VALUES(?,?,?) ON CONFLICT(task_id) DO UPDATE SET policy_json=excluded.policy_json, updated_at=excluded.updated_at", params![task,serde_json::to_string(policy)?,now_ts()])?;
        self.event(
            "policy.task_set",
            "task",
            task,
            "user",
            serde_json::to_value(policy)?,
        )
    }

    pub fn lease_next(&self, controller_id: &str) -> Result<Option<DispatchUnit>> {
        let tasks = self.list_tasks()?;
        for task in tasks.into_iter().filter(|t| t.status == TaskStatus::Queued) {
            if task.attempt_count >= task.max_attempts {
                self.transition_task(
                    &task.id,
                    TaskStatus::Failed,
                    "scheduler",
                    Some("max attempts exhausted"),
                )?;
                continue;
            }
            if !self.dependencies_met(&task.id)? {
                self.transition_task(
                    &task.id,
                    TaskStatus::Blocked,
                    "scheduler",
                    Some("dependencies not met"),
                )?;
                continue;
            }
            let project = self.get_project_by_id(&task.project_id)?;
            if project.status == "paused" {
                continue;
            }
            if Self::writes_project_files(&task)
                && git_ops::is_git_repo(std::path::Path::new(&project.root_path))
                && task.feature_id.is_none()
            {
                self.transition_task(&task.id,TaskStatus::Blocked,"scheduler",Some("coder task targets a git repo but has no feature_id; refusing unisolated dispatch"))?;
                continue;
            }
            let agent = match self.find_available_agent_for_specialty(&task.agent_specialty) {
                Ok(a) => a,
                Err(_) => {
                    self.event(
                        "task.no_available_agent",
                        "task",
                        &task.id,
                        "scheduler",
                        serde_json::json!({"specialty":task.agent_specialty}),
                    )?;
                    continue;
                }
            };
            let policy = self.get_policy_for_task(&task)?;
            let pre = crate::policy::predispatch(&policy);
            if !pre.allowed {
                self.request_dispatch_approval(&project.id, &task)?;
                self.transition_task(
                    &task.id,
                    TaskStatus::HumanReviewRequired,
                    "security-policy",
                    Some(&pre.reason),
                )?;
                continue;
            }
            let worktree_path = match self.prepare_worktree_for_dispatch(&task, &project) {
                Ok(path) => path,
                Err(e) => {
                    self.transition_task(
                        &task.id,
                        TaskStatus::Blocked,
                        "worktree",
                        Some(&e.to_string()),
                    )?;
                    continue;
                }
            };
            let attempt_id = new_id("attempt");
            let ts = now_ts();
            let changed=self.conn.execute("UPDATE tasks SET status='leased', assigned_agent_id=?, leased_by=?, lease_expires_at=?, attempt_count=attempt_count+1, updated_at=? WHERE id=? AND status='queued' AND (SELECT COUNT(*) FROM tasks WHERE assigned_agent_id=? AND status IN ('leased','running')) < ?", params![agent.id,controller_id,ts + policy.max_runtime_seconds as i64,ts,task.id,agent.id,agent.max_concurrent_tasks])?;
            if changed != 1 {
                self.event(
                    "task.lease_race_lost",
                    "task",
                    &task.id,
                    "dispatcher",
                    serde_json::json!({"agent":agent.name}),
                )?;
                continue;
            }
            self.conn.execute("INSERT INTO task_attempts(id,task_id,agent_id,status,started_at) VALUES(?,?,?,'leased',?)", params![attempt_id,task.id,agent.id,ts])?;
            self.event("task.leased","task",&task.id,"dispatcher",serde_json::json!({"agent":agent.name,"attempt":attempt_id,"active_for_agent":self.active_task_count_for_agent(&agent.id)?}))?;
            return Ok(Some(DispatchUnit {
                task: self.get_task(&task.id)?,
                agent,
                project,
                policy,
                attempt_id,
                worktree_path,
            }));
        }
        Ok(None)
    }
    pub fn mark_running(&self, task_id: &str, attempt_id: &str) -> Result<()> {
        self.transition_task(task_id, TaskStatus::Running, "dispatcher", None)?;
        self.conn.execute(
            "UPDATE task_attempts SET status='running' WHERE id=?",
            [attempt_id],
        )?;
        Ok(())
    }
    pub fn complete_attempt(&self, unit: &DispatchUnit, result: &AgentResult) -> Result<()> {
        let ts = now_ts();
        self.conn.execute(
            "UPDATE task_attempts SET status='completed', completed_at=?, result_json=? WHERE id=?",
            params![ts, serde_json::to_string(result)?, unit.attempt_id],
        )?;
        self.conn.execute(
            "UPDATE tasks SET result_summary=?, updated_at=? WHERE id=?",
            params![result.summary, ts, unit.task.id],
        )?;
        for a in &result.artifacts {
            self.conn.execute("INSERT INTO artifacts(id,project_id,task_id,artifact_type,path,sha256,created_at) VALUES(?,?,?,?,?,?,?)", params![new_id("artifact"),unit.project.id,unit.task.id,a.artifact_type,a.path,a.sha256,ts])?;
        }
        for c in &result.commands_run {
            self.conn.execute("INSERT INTO command_audit(id,project_id,task_id,attempt_id,command,exit_code,allowed,reason,created_at) VALUES(?,?,?,?,?,?,?,?,?)", params![new_id("cmd"),unit.project.id,unit.task.id,unit.attempt_id,c.command,c.exit_code,1i64,"reported",ts])?;
        }
        for f in &result.files_modified {
            self.conn.execute("INSERT INTO file_changes(id,task_id,path,change_type,lines_added,lines_removed,created_at) VALUES(?,?,?,?,?,?,?)", params![new_id("change"),unit.task.id,f.path,f.change_type,f.lines_added,f.lines_removed,ts])?;
        }
        self.transition_task(&unit.task.id, TaskStatus::AgentCompleted, "agent", None)?;

        if unit.task.agent_specialty == "orchestrator" && unit.task.stage == "review" {
            self.apply_review_decision(&unit.task.id, result)?;
            self.transition_task(&unit.task.id, TaskStatus::Completed, "review", None)?;
        } else if unit.task.risk_level.requires_human_preapproval()
            && unit.task.completion_approved_at.is_none()
        {
            self.request_completion_approval(&unit.project.id, &unit.task)?;
            self.transition_task(
                &unit.task.id,
                TaskStatus::HumanReviewRequired,
                "security-policy",
                Some("human approval required for completed high-risk work"),
            )?;
        } else {
            self.create_review_for(&unit.task)?;
            self.transition_task(&unit.task.id, TaskStatus::ReviewQueued, "dispatcher", None)?;
        }
        Ok(())
    }
    pub fn fail_attempt(
        &self,
        unit: &DispatchUnit,
        status: TaskStatus,
        reason: &str,
    ) -> Result<()> {
        let ts = now_ts();
        self.conn.execute(
            "UPDATE task_attempts SET status=?, completed_at=?, error=? WHERE id=?",
            params![status.as_str(), ts, reason, unit.attempt_id],
        )?;
        self.conn.execute(
            "UPDATE tasks SET result_summary=?, updated_at=? WHERE id=?",
            params![reason, ts, unit.task.id],
        )?;
        self.transition_task(&unit.task.id, status, "dispatcher", Some(reason))
    }
    fn create_review_for(&self, task: &Task) -> Result<()> {
        let id = new_id("review");
        let ts = now_ts();
        self.conn.execute(
            "INSERT INTO reviews(id,project_id,task_id,status,created_at) VALUES(?,?,?,'queued',?)",
            params![id, task.project_id, task.id, ts],
        )?;
        let title = format!("Review: {}", task.title);
        let prompt = format!(
            r#"Review parent task {task_id}.

Acceptance criteria:
{acceptance}

Agent completion summary:
{summary:?}

Return JSON matching this schema:
{{
  "status": "success",
  "summary": "short review summary",
  "review_decision": "approved | needs_revision | rejected | human_review_required",
  "review_notes": "specific rationale and any required follow-up",
  "artifacts": [],
  "files_created": [],
  "files_modified": [],
  "commands_run": [],
  "risks_found": [],
  "followup_recommendations": []
}}

Do not return generic success without a review_decision."#,
            task_id = task.id,
            acceptance = task.acceptance_criteria,
            summary = task.result_summary,
        );
        let review_task = self.create_task(
            &task.project_id,
            None,
            &title,
            "Review completed agent work",
            "orchestrator",
            RiskLevel::Planning,
            &prompt,
            "Structured review decision recorded",
            "review",
            task.priority + 1,
        )?;
        self.conn.execute(
            "UPDATE tasks SET parent_task_id=? WHERE id=?",
            params![task.id, review_task.id],
        )?;
        self.event(
            "review.created",
            "task",
            &task.id,
            "controller",
            serde_json::json!({"review_task":review_task.id}),
        )
    }

    fn apply_review_decision(&self, review_task_id: &str, result: &AgentResult) -> Result<()> {
        let review_task = self.get_task(review_task_id)?;
        let parent: Option<String> = self
            .conn
            .query_row(
                "SELECT parent_task_id FROM tasks WHERE id=?",
                [&review_task.id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(pid) = parent else {
            return Ok(());
        };
        let decision = normalize_review_decision(result)?;
        let ts = now_ts();
        self.conn.execute(
            "UPDATE reviews SET status=?, decision=?, summary=?, completed_at=? WHERE task_id=?",
            params![
                &decision,
                &decision,
                result.review_notes.as_deref().or(Some(&result.summary)),
                ts,
                pid
            ],
        )?;

        let parent_task = self.get_task(&pid)?;
        if parent_task.status == TaskStatus::ReviewQueued {
            self.transition_task(
                &pid,
                TaskStatus::UnderReview,
                "orchestrator",
                Some("structured review decision received"),
            )?;
        }

        match decision.as_str() {
            "approved" => {
                if let Err(e) = self.squash_merge_task_worktree(&pid, result) {
                    self.transition_task(
                        &pid,
                        TaskStatus::NeedsRevision,
                        "git",
                        Some(&format!("approval merge failed: {e}")),
                    )?;
                    self.event(
                        "git.worktree_merge_failed",
                        "task",
                        &pid,
                        "controller",
                        serde_json::json!({"error":e.to_string(),"review_task":review_task.id}),
                    )?;
                    return Ok(());
                }
                self.transition_task(
                    &pid,
                    TaskStatus::Approved,
                    "orchestrator",
                    result.review_notes.as_deref().or(Some("review approved")),
                )?;
                self.transition_task(&pid, TaskStatus::Completed, "orchestrator", None)?;
                self.mark_feature_ready_if_complete(parent_task.feature_id.as_deref())?;
                self.event(
                    "review.parent_approved",
                    "task",
                    &pid,
                    "orchestrator",
                    serde_json::json!({"review_task":review_task.id,"decision":decision}),
                )?;
            }
            "needs_revision" => {
                self.transition_task(
                    &pid,
                    TaskStatus::NeedsRevision,
                    "orchestrator",
                    result
                        .review_notes
                        .as_deref()
                        .or(Some("review requested revision")),
                )?;
                let parent = self.get_task(&pid)?;
                let revision_prompt = result
                    .review_notes
                    .as_deref()
                    .unwrap_or("Address review findings and resubmit.");
                let _ = self.create_task(
                    &parent.project_id,
                    parent.feature_id.as_deref(),
                    &format!("Revision: {}", parent.title),
                    "Revision requested by review",
                    &parent.agent_specialty,
                    RiskLevel::Low,
                    revision_prompt,
                    &parent.acceptance_criteria,
                    &parent.stage,
                    parent.priority + 1,
                )?;
                self.event(
                    "review.parent_needs_revision",
                    "task",
                    &pid,
                    "orchestrator",
                    serde_json::json!({"review_task":review_task.id}),
                )?;
            }
            "rejected" => {
                self.transition_task(
                    &pid,
                    TaskStatus::Rejected,
                    "orchestrator",
                    result
                        .review_notes
                        .as_deref()
                        .or(Some("review rejected result")),
                )?;
                self.event(
                    "review.parent_rejected",
                    "task",
                    &pid,
                    "orchestrator",
                    serde_json::json!({"review_task":review_task.id}),
                )?;
            }
            "human_review_required" => {
                self.transition_task(
                    &pid,
                    TaskStatus::HumanReviewRequired,
                    "orchestrator",
                    result
                        .review_notes
                        .as_deref()
                        .or(Some("review escalated to human")),
                )?;
                let p = self.get_project_by_id(&parent_task.project_id)?;
                self.create_approval(
                    &p.id,
                    Some(&pid),
                    parent_task.risk_level,
                    result
                        .review_notes
                        .as_deref()
                        .unwrap_or("Review escalated for human decision"),
                    "orchestrator-review",
                )?;
                self.event(
                    "review.parent_human_escalated",
                    "task",
                    &pid,
                    "orchestrator",
                    serde_json::json!({"review_task":review_task.id}),
                )?;
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    pub fn create_approval(
        &self,
        project_id: &str,
        task_id: Option<&str>,
        risk: RiskLevel,
        prompt: &str,
        requested_by: &str,
    ) -> Result<Approval> {
        let id = new_id("approval");
        let ts = now_ts();
        self.conn.execute("INSERT INTO approval_requests(id,project_id,task_id,requested_by,risk_level,prompt,options_json,created_at) VALUES(?,?,?,?,?,?,?,?)", params![id,project_id,task_id,requested_by,risk.as_str(),prompt,"[\"approve\",\"reject\",\"approve_with_modifications\",\"create_revision_task\"]",ts])?;
        self.conn.execute("INSERT INTO notification_outbox(id,channel,recipient,subject,body,status,created_at) VALUES(?,?,?,?,?,'pending',?)", params![new_id("notify"),"console","user","Approval required",prompt,ts])?;
        self.event(
            "approval.requested",
            "approval",
            &id,
            requested_by,
            serde_json::json!({"task_id":task_id}),
        )?;
        self.get_approval(&id)
    }
    pub fn get_approval(&self, id: &str) -> Result<Approval> {
        self.conn.query_row("SELECT id,project_id,task_id,risk_level,prompt,decision,decision_by,created_at,decision_at FROM approval_requests WHERE id=?",[id],approval_row).map_err(Into::into)
    }
    pub fn list_approvals(&self, all: bool) -> Result<Vec<Approval>> {
        let sql = if all {
            "SELECT id,project_id,task_id,risk_level,prompt,decision,decision_by,created_at,decision_at FROM approval_requests ORDER BY created_at DESC"
        } else {
            "SELECT id,project_id,task_id,risk_level,prompt,decision,decision_by,created_at,decision_at FROM approval_requests WHERE decision IS NULL ORDER BY created_at"
        };
        let mut s = self.conn.prepare(sql)?;
        let rows = s
            .query_map([], approval_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn mark_dispatch_approved(&self, task_id: &str, ts: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET dispatch_approved_at=?, updated_at=? WHERE id=?",
            params![ts, ts, task_id],
        )?;
        self.event(
            "approval.dispatch_satisfied",
            "task",
            task_id,
            "approval",
            serde_json::json!({"dispatch_approved_at":ts}),
        )
    }
    pub fn mark_completion_approved(&self, task_id: &str, ts: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET completion_approved_at=?, updated_at=? WHERE id=?",
            params![ts, ts, task_id],
        )?;
        self.event(
            "approval.completion_satisfied",
            "task",
            task_id,
            "approval",
            serde_json::json!({"completion_approved_at":ts}),
        )
    }
    fn request_dispatch_approval(&self, project_id: &str, task: &Task) -> Result<()> {
        let existing: Option<String> = self.conn.query_row(
            "SELECT id FROM approval_requests WHERE task_id=? AND decision IS NULL ORDER BY created_at DESC LIMIT 1",
            [&task.id],
            |r| r.get(0),
        ).optional()?;
        if existing.is_none() {
            self.create_approval(
                project_id,
                Some(&task.id),
                task.risk_level,
                &format!("Approve dispatch for high-risk task '{}' ?", task.title),
                "security-policy",
            )?;
        }
        Ok(())
    }
    fn request_completion_approval(&self, project_id: &str, task: &Task) -> Result<()> {
        let existing: Option<String> = self.conn.query_row(
            "SELECT id FROM approval_requests WHERE task_id=? AND decision IS NULL ORDER BY created_at DESC LIMIT 1",
            [&task.id],
            |r| r.get(0),
        ).optional()?;
        if existing.is_none() {
            self.create_approval(
                project_id,
                Some(&task.id),
                task.risk_level,
                &format!(
                    "Approve completed high-risk task '{}' before review/finalization?",
                    task.title
                ),
                "completion-policy",
            )?;
        }
        Ok(())
    }
    fn has_review_escalation(&self, task_id: &str) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM reviews WHERE task_id=? AND status='human_review_required'",
            [task_id],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }
    pub fn decide_approval(
        &self,
        id: &str,
        decision: &str,
        by: &str,
        note: Option<&str>,
    ) -> Result<()> {
        let a = self.get_approval(id)?;
        let ts = now_ts();
        self.conn.execute(
            "UPDATE approval_requests SET decision=?, decision_by=?, decision_at=? WHERE id=?",
            params![decision, by, ts, id],
        )?;
        if let Some(tid) = a.task_id {
            match decision {
                "approve" | "approve_with_modifications" => {
                    let t = self.get_task(&tid)?;
                    match t.status {
                        TaskStatus::HumanReviewRequired if t.dispatch_approved_at.is_none() => {
                            self.mark_dispatch_approved(&tid, ts)?;
                            self.transition_task(
                                &tid,
                                TaskStatus::Queued,
                                "approval",
                                note.or(Some("approved for dispatch")),
                            )?;
                        }
                        TaskStatus::HumanReviewRequired if self.has_review_escalation(&tid)? => {
                            self.transition_task(
                                &tid,
                                TaskStatus::Approved,
                                "approval",
                                note.or(Some("human approved escalated review")),
                            )?;
                            self.transition_task(&tid, TaskStatus::Completed, "approval", None)?;
                        }
                        TaskStatus::HumanReviewRequired
                            if t.attempt_count > 0 && t.completion_approved_at.is_none() =>
                        {
                            self.mark_completion_approved(&tid, ts)?;
                            self.create_review_for(&t)?;
                            self.transition_task(
                                &tid,
                                TaskStatus::ReviewQueued,
                                "approval",
                                note.or(Some("approved completed work for review")),
                            )?;
                        }
                        TaskStatus::HumanReviewRequired => {
                            self.mark_dispatch_approved(&tid, ts)?;
                            self.transition_task(
                                &tid,
                                TaskStatus::Queued,
                                "approval",
                                note.or(Some("approved for dispatch")),
                            )?;
                        }
                        _ => {
                            self.mark_dispatch_approved(&tid, ts)?;
                            if t.status == TaskStatus::Queued {
                                self.event(
                                    "approval.already_queued",
                                    "task",
                                    &tid,
                                    "approval",
                                    serde_json::json!({"approval_id":id}),
                                )?;
                            } else {
                                self.event("approval.recorded_no_transition","task",&tid,"approval",serde_json::json!({"approval_id":id,"status":t.status.as_str()}))?;
                            }
                        }
                    }
                }
                "reject" => self.transition_task(
                    &tid,
                    TaskStatus::Rejected,
                    "approval",
                    note.or(Some("rejected")),
                )?,
                "create_revision_task" => {
                    let t = self.get_task(&tid)?;
                    self.transition_task(&tid, TaskStatus::NeedsRevision, "approval", note)?;
                    let p = self.get_project_by_id(&t.project_id)?;
                    let _ = self.create_task(
                        &p.id,
                        t.feature_id.as_deref(),
                        &format!("Revision: {}", t.title),
                        "Human-requested revision",
                        &t.agent_specialty,
                        RiskLevel::Low,
                        note.unwrap_or(&t.prompt),
                        &t.acceptance_criteria,
                        &t.stage,
                        t.priority + 1,
                    )?;
                }
                _ => {}
            }
        }
        self.event(
            "approval.decided",
            "approval",
            id,
            by,
            serde_json::json!({"decision":decision,"note":note}),
        )
    }

    pub fn recent_events(&self, limit: i64) -> Result<Vec<Event>> {
        let mut s=self.conn.prepare("SELECT id,event_type,aggregate_type,aggregate_id,actor,payload_json,created_at FROM events ORDER BY id DESC LIMIT ?")?;
        let rows = s
            .query_map([limit], event_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn pending_notifications(
        &self,
        all: bool,
    ) -> Result<Vec<(String, String, String, String)>> {
        let sql = if all {
            "SELECT id,channel,recipient,body FROM notification_outbox ORDER BY created_at DESC"
        } else {
            "SELECT id,channel,recipient,body FROM notification_outbox WHERE status='pending' ORDER BY created_at"
        };
        let mut s = self.conn.prepare(sql)?;
        let rows = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn mark_notification_sent(&self, id: &str) -> Result<()> {
        self.conn.execute("UPDATE notification_outbox SET status='sent', sent_at=?, attempt_count=attempt_count+1 WHERE id=?", params![now_ts(),id])?;
        Ok(())
    }
    pub fn recover_expired_leases(&self) -> Result<usize> {
        let now = now_ts();
        let mut s=self.conn.prepare("SELECT id FROM tasks WHERE status IN ('leased','running') AND lease_expires_at IS NOT NULL AND lease_expires_at < ?")?;
        let ids = s
            .query_map([now], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in &ids {
            self.transition_task(id, TaskStatus::TimedOut, "reaper", Some("expired lease"))?;
        }
        Ok(ids.len())
    }

    pub fn record_git_ref(
        &self,
        project: &str,
        feature: Option<&str>,
        branch: &str,
        head: Option<&str>,
    ) -> Result<()> {
        let p = self.get_project_by_name_or_id(project)?;
        let fid = feature
            .map(|f| self.get_feature_by_name_or_id(&p.id, f).map(|x| x.id))
            .transpose()?;
        self.conn.execute("INSERT INTO git_refs(id,project_id,feature_id,branch_name,head_commit,status,created_at,updated_at) VALUES(?,?,?,?,?,'active',?,?)", params![new_id("gitref"),p.id,fid,branch,head,now_ts(),now_ts()])?;
        Ok(())
    }
    pub fn record_task_commit(&self, task: &str, commit: &str, branch: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO task_commits(task_id,commit_hash,branch_name,created_at) VALUES(?,?,?,?)",
            params![task, commit, branch, now_ts()],
        )?;
        self.event(
            "git.task_commit_recorded",
            "task",
            task,
            "user",
            serde_json::json!({"commit":commit,"branch":branch}),
        )
    }

    /// Record a worktree-tracked git_refs row created for `task_id`. Returns the
    /// new row id. M1: worktree pipeline.
    pub fn create_worktree_ref(
        &self,
        project_id: &str,
        feature_id: Option<&str>,
        task_id: &str,
        branch: &str,
        worktree_path: &str,
        base_ref: &str,
        base_commit: &str,
    ) -> Result<String> {
        let id = new_id("gitref");
        let ts = now_ts();
        self.conn.execute(
            "INSERT INTO git_refs(id,project_id,feature_id,task_id,branch_name,worktree_path,base_ref,base_commit,head_commit,status,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?, 'active',?,?)",
            params![id, project_id, feature_id, task_id, branch, worktree_path, base_ref, base_commit, base_commit, ts, ts],
        )?;
        self.event("git.worktree_created","task",task_id,"controller",
            serde_json::json!({"branch":branch,"worktree_path":worktree_path,"base_ref":base_ref,"base_commit":base_commit}))?;
        Ok(id)
    }

    /// Update head_commit and status for a worktree git_refs row.
    pub fn update_worktree_ref(
        &self,
        id: &str,
        head_commit: Option<&str>,
        status: Option<&str>,
    ) -> Result<()> {
        let ts = now_ts();
        self.conn.execute(
            "UPDATE git_refs SET head_commit=COALESCE(?,head_commit), status=COALESCE(?,status), updated_at=? WHERE id=?",
            params![head_commit, status, ts, id],
        )?;
        Ok(())
    }

    pub fn get_worktree_ref_for_task(&self, task_id: &str) -> Result<Option<WorktreeRef>> {
        self.conn.query_row(
            "SELECT id,project_id,feature_id,task_id,branch_name,worktree_path,base_ref,base_commit,head_commit,status FROM git_refs WHERE task_id=? AND status IN ('active','merged') ORDER BY created_at DESC LIMIT 1",
            [task_id],
            worktree_ref_row,
        ).optional().map_err(Into::into)
    }

    pub fn list_worktree_refs(
        &self,
        project: Option<&str>,
        only_active: bool,
    ) -> Result<Vec<WorktreeRef>> {
        let base = "SELECT id,project_id,feature_id,task_id,branch_name,worktree_path,base_ref,base_commit,head_commit,status FROM git_refs";
        let mut sql = String::from(base);
        let mut clauses: Vec<String> = Vec::new();
        let mut binds: Vec<String> = Vec::new();
        if let Some(p) = project {
            let proj = self.get_project_by_name_or_id(p)?;
            clauses.push("project_id=?".into());
            binds.push(proj.id);
        }
        if only_active {
            clauses.push("status='active'".into());
        }
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY created_at DESC");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = if binds.is_empty() {
            stmt.query_map([], worktree_ref_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let params: Vec<&dyn rusqlite::ToSql> =
                binds.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            stmt.query_map(params.as_slice(), worktree_ref_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(rows)
    }

    fn squash_merge_task_worktree(&self, task_id: &str, result: &AgentResult) -> Result<()> {
        let Some(row) = self.get_worktree_ref_for_task(task_id)? else {
            return Ok(());
        };
        if row.status != "active" {
            return Ok(());
        }
        let Some(wt) = row.worktree_path.as_deref() else {
            return Ok(());
        };
        let project = self.get_project_by_id(&row.project_id)?;
        let task = self.get_task(task_id)?;
        let repo = std::path::Path::new(&project.root_path);
        let wt_path = std::path::Path::new(wt);
        let feature_branch = row.base_ref.as_deref().unwrap_or(&project.default_branch);
        let repo_lock = git_ops::lock_for_repo(repo);
        let _repo_guard = repo_lock.lock().expect("worktree repo lock poisoned");
        if !git_ops::worktree_is_clean(wt_path)? {
            git_ops::commit_all_if_dirty(wt_path, &format!("Controller snapshot for {}", task.id))?;
        }
        git_ops::rebase_onto(wt_path, feature_branch)?;
        let message = format!(
            "{}

Task: {}
Risk: {}
Agent: {}
Approved-by: orchestrator

{}",
            task.title, task.id, task.risk_level, task.agent_specialty, result.summary
        );
        let commit =
            git_ops::squash_merge_branch(repo, feature_branch, &row.branch_name, &message)?;
        self.record_task_commit(task_id, &commit, feature_branch)?;
        self.update_worktree_ref(&row.id, Some(&commit), Some("merged"))?;
        let _ = git_ops::remove_worktree(repo, wt_path, false);
        self.event("git.worktree_squash_merged","task",task_id,"controller",serde_json::json!({"branch":row.branch_name,"feature_branch":feature_branch,"commit":commit,"worktree_removed":!wt_path.exists()}))
    }

    fn mark_feature_ready_if_complete(&self, feature_id: Option<&str>) -> Result<()> {
        let Some(feature_id) = feature_id else {
            return Ok(());
        };
        let remaining: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE feature_id=? AND stage!='review' AND status NOT IN ('completed','cancelled')",
            [feature_id],
            |r| r.get(0),
        )?;
        if remaining == 0 {
            self.conn.execute(
                "UPDATE features SET merge_status='ready_for_pr', updated_at=? WHERE id=? AND merge_status!='merged'",
                params![now_ts(), feature_id],
            )?;
            self.event(
                "feature.ready_for_pr",
                "feature",
                feature_id,
                "controller",
                serde_json::json!({}),
            )?;
        }
        Ok(())
    }
    pub fn pause_project(&self, project: &str) -> Result<()> {
        self.set_project_status(project, "paused")
    }
    pub fn resume_project(&self, project: &str) -> Result<()> {
        self.set_project_status(project, "active")
    }

    pub fn enqueue_command(
        &self,
        command_type: &str,
        payload: &serde_json::Value,
        requested_by: &str,
    ) -> Result<ControllerCommand> {
        let id = new_id("cmd");
        let ts = now_ts();
        self.conn.execute("INSERT INTO controller_commands(id,command_type,payload_json,status,requested_by,created_at) VALUES(?,?,?,?,?,?)", params![id,command_type,payload.to_string(),"pending",requested_by,ts])?;
        self.event(
            "command.enqueued",
            "command",
            &id,
            requested_by,
            serde_json::json!({"command_type":command_type}),
        )?;
        self.get_command(&id)
    }

    pub fn get_command(&self, id: &str) -> Result<ControllerCommand> {
        self.conn.query_row("SELECT id,command_type,payload_json,status,requested_by,claimed_by,created_at,claimed_at,completed_at,result_json,error FROM controller_commands WHERE id=?", [id], command_row)
            .optional()?.ok_or_else(|| anyhow!("controller command not found: {id}"))
    }

    pub fn list_commands(&self, all: bool) -> Result<Vec<ControllerCommand>> {
        let sql = if all {
            "SELECT id,command_type,payload_json,status,requested_by,claimed_by,created_at,claimed_at,completed_at,result_json,error FROM controller_commands ORDER BY created_at DESC"
        } else {
            "SELECT id,command_type,payload_json,status,requested_by,claimed_by,created_at,claimed_at,completed_at,result_json,error FROM controller_commands WHERE status IN ('pending','claimed','running') ORDER BY created_at"
        };
        let mut s = self.conn.prepare(sql)?;
        let rows = s
            .query_map([], command_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn claim_next_command(&self, processor_id: &str) -> Result<Option<ControllerCommand>> {
        let next:Option<String>=self.conn.query_row("SELECT id FROM controller_commands WHERE status='pending' ORDER BY created_at LIMIT 1", [], |r| r.get(0)).optional()?;
        if let Some(id) = next {
            let ts = now_ts();
            let changed=self.conn.execute("UPDATE controller_commands SET status='claimed', claimed_by=?, claimed_at=? WHERE id=? AND status='pending'", params![processor_id,ts,id])?;
            if changed == 1 {
                self.event(
                    "command.claimed",
                    "command",
                    &id,
                    processor_id,
                    serde_json::json!({}),
                )?;
                return self.get_command(&id).map(Some);
            }
        }
        Ok(None)
    }

    pub fn mark_command_running(&self, id: &str, processor_id: &str) -> Result<()> {
        self.conn.execute("UPDATE controller_commands SET status='running', claimed_by=COALESCE(claimed_by, ?), claimed_at=COALESCE(claimed_at, ?) WHERE id=? AND status IN ('pending','claimed')", params![processor_id,now_ts(),id])?;
        self.event(
            "command.running",
            "command",
            id,
            processor_id,
            serde_json::json!({}),
        )
    }

    pub fn complete_command(
        &self,
        id: &str,
        result: &serde_json::Value,
        processor_id: &str,
    ) -> Result<()> {
        self.conn.execute("UPDATE controller_commands SET status='completed', completed_at=?, result_json=?, error=NULL WHERE id=?", params![now_ts(),result.to_string(),id])?;
        self.event(
            "command.completed",
            "command",
            id,
            processor_id,
            result.clone(),
        )
    }

    pub fn fail_command(&self, id: &str, error: &str, processor_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE controller_commands SET status='failed', completed_at=?, error=? WHERE id=?",
            params![now_ts(), error, id],
        )?;
        self.event(
            "command.failed",
            "command",
            id,
            processor_id,
            serde_json::json!({"error":error}),
        )
    }
}

fn normalize_review_decision(result: &AgentResult) -> Result<String> {
    let mut raw = result.review_decision.clone().unwrap_or_default();
    if raw.trim().is_empty() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&result.summary) {
            if let Some(s) = v.get("review_decision").and_then(|x| x.as_str()) {
                raw = s.to_string();
            }
        }
    }
    let raw = raw.trim().to_lowercase();
    let decision = match raw.as_str() {
        "approved" | "approve" | "accepted" | "accept" => "approved",
        "needs_revision" | "revision" | "revise" | "changes_requested" => "needs_revision",
        "rejected" | "reject" => "rejected",
        "human_review_required" | "human" | "escalate" | "escalated" => "human_review_required",
        _ => anyhow::bail!("review task did not return a valid review_decision; expected approved, needs_revision, rejected, or human_review_required"),
    };
    Ok(decision.to_string())
}

fn project_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: r.get(0)?,
        name: r.get(1)?,
        root_path: r.get(2)?,
        repo_url: r.get(3)?,
        status: r.get(4)?,
        default_branch: r.get(5)?,
    })
}
fn feature_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Feature> {
    Ok(Feature {
        id: r.get(0)?,
        project_id: r.get(1)?,
        name: r.get(2)?,
        summary: r.get(3)?,
        branch_name: r.get(4)?,
        status: r.get(5)?,
        merge_status: r.get(6)?,
    })
}
fn agent_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Agent> {
    Ok(Agent {
        id: r.get(0)?,
        name: r.get(1)?,
        specialty: r.get(2)?,
        adapter: r.get(3)?,
        command_template: r.get(4)?,
        max_concurrent_tasks: r.get(5)?,
        status: r.get(6)?,
    })
}
fn task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        project_id: r.get(1)?,
        feature_id: r.get(2)?,
        title: r.get(3)?,
        summary: r.get(4)?,
        prompt: r.get(5)?,
        acceptance_criteria: r.get(6)?,
        stage: r.get(7)?,
        status: r.get::<_, String>(8)?.parse().unwrap_or(TaskStatus::Failed),
        agent_specialty: r.get(9)?,
        assigned_agent_id: r.get(10)?,
        risk_level: r.get::<_, String>(11)?.parse().unwrap_or(RiskLevel::Low),
        priority: r.get(12)?,
        attempt_count: r.get(13)?,
        max_attempts: r.get(14)?,
        result_summary: r.get(15)?,
        blocked_reason: r.get(16)?,
        dispatch_approved_at: r.get(17)?,
        completion_approved_at: r.get(18)?,
    })
}
fn event_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    Ok(Event {
        id: r.get(0)?,
        event_type: r.get(1)?,
        aggregate_type: r.get(2)?,
        aggregate_id: r.get(3)?,
        actor: r.get(4)?,
        payload_json: r.get(5)?,
        created_at: r.get(6)?,
    })
}
fn approval_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Approval> {
    Ok(Approval {
        id: r.get(0)?,
        project_id: r.get(1)?,
        task_id: r.get(2)?,
        risk_level: r.get(3)?,
        prompt: r.get(4)?,
        decision: r.get(5)?,
        decision_by: r.get(6)?,
        created_at: r.get(7)?,
        decision_at: r.get(8)?,
    })
}

fn command_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ControllerCommand> {
    Ok(ControllerCommand {
        id: r.get(0)?,
        command_type: r.get(1)?,
        payload_json: r.get(2)?,
        status: r.get(3)?,
        requested_by: r.get(4)?,
        claimed_by: r.get(5)?,
        created_at: r.get(6)?,
        claimed_at: r.get(7)?,
        completed_at: r.get(8)?,
        result_json: r.get(9)?,
        error: r.get(10)?,
    })
}

fn worktree_ref_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorktreeRef> {
    Ok(WorktreeRef {
        id: r.get(0)?,
        project_id: r.get(1)?,
        feature_id: r.get(2)?,
        task_id: r.get(3)?,
        branch_name: r.get(4)?,
        worktree_path: r.get(5)?,
        base_ref: r.get(6)?,
        base_commit: r.get(7)?,
        head_commit: r.get(8)?,
        status: r.get(9)?,
    })
}
