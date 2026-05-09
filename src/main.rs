mod agents;
mod api;
mod commands;
mod config;
mod db;
mod dispatcher;
mod git_ops;
mod models;
mod policy;
mod workflow;

use anyhow::Result;
use clap::{Parser, Subcommand};
use config::ControllerConfig;
use db::Database;
use models::*;
use std::{path::PathBuf, str::FromStr};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "agent-controller",
    version,
    about = "Local-first asynchronous agent workflow controller"
)]
struct Cli {
    /// Path to the controller config file. If omitted, the controller checks
    /// AGENT_CONTROLLER_CONFIG, ./agent-controller.toml, ./config/agent-controller.toml,
    /// and /etc/agent-controller/config.toml.
    #[arg(long, global = true, env = "AGENT_CONTROLLER_CONFIG")]
    config: Option<PathBuf>,

    /// Override the database path from config. Prefer using config for service installs.
    #[arg(long, global = true, env = "AGENT_CONTROLLER_DB")]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}
#[derive(Subcommand)]
enum Commands {
    InitDb,
    ShowConfig,
    Doctor,
    CheckDb,
    Backup {
        #[arg(long)]
        dest: PathBuf,
    },
    CreateProject {
        #[arg(long)]
        name: String,
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        repo_url: Option<String>,
    },
    ListProjects,
    PauseProject {
        #[arg(long)]
        project: String,
    },
    ResumeProject {
        #[arg(long)]
        project: String,
    },
    CreateFeature {
        #[arg(long)]
        project: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long)]
        branch: Option<String>,
    },
    ListFeatures {
        #[arg(long)]
        project: Option<String>,
    },
    UpdateFeatureStatus {
        #[arg(long)]
        feature: String,
        #[arg(long)]
        status: String,
    },
    InitRepo {
        #[arg(long)]
        project: String,
    },
    CreateFeatureBranch {
        #[arg(long)]
        project: String,
        #[arg(long)]
        feature: String,
        #[arg(long)]
        branch: Option<String>,
    },
    RecordTaskCommit {
        #[arg(long)]
        task: String,
        #[arg(long)]
        commit: String,
        #[arg(long)]
        branch: String,
    },
    MergeFeature {
        #[arg(long)]
        project: String,
        #[arg(long)]
        feature: String,
    },
    RegisterAgent {
        #[arg(long)]
        name: String,
        #[arg(long)]
        specialty: String,
        #[arg(long, default_value = "mock")]
        adapter: String,
        #[arg(long)]
        command_template: Option<String>,
        #[arg(long = "capability")]
        capabilities: Vec<String>,
    },
    ListAgents,
    AgentHealth {
        #[arg(long)]
        agent: String,
    },
    CreateTask {
        #[arg(long)]
        project: String,
        #[arg(long)]
        feature: Option<String>,
        #[arg(long)]
        title: String,
        #[arg(long)]
        summary: String,
        #[arg(long)]
        specialty: String,
        #[arg(long, default_value = "low")]
        risk: String,
        #[arg(long)]
        prompt: String,
        #[arg(
            long,
            default_value = "Complete the task and return a structured result."
        )]
        acceptance_criteria: String,
        #[arg(long, default_value = "implementation")]
        stage: String,
        #[arg(long, default_value_t = 0)]
        priority: i64,
    },
    AddDependency {
        #[arg(long)]
        task: String,
        #[arg(long)]
        depends_on: String,
        #[arg(long, default_value = "blocks")]
        dependency_type: String,
    },
    ListTasks,
    CancelTask {
        #[arg(long)]
        task: String,
    },
    RetryTask {
        #[arg(long)]
        task: String,
        #[arg(long)]
        reason: Option<String>,
    },
    RunOnce,
    Run {
        #[arg(long)]
        interval: Option<u64>,
    },
    RecoverExpiredLeases,
    Events {
        #[arg(long, default_value_t = 20)]
        limit: i64,
    },
    ListApprovals {
        #[arg(long, default_value_t = false)]
        all: bool,
    },
    DecideApproval {
        #[arg(long)]
        id: String,
        #[arg(long)]
        decision: String,
        #[arg(long, default_value = "user")]
        by: String,
        #[arg(long)]
        note: Option<String>,
    },
    ListNotifications {
        #[arg(long, default_value_t = false)]
        all: bool,
    },
    ProcessNotifications,
    SetProjectPolicy {
        #[arg(long)]
        project: String,
        #[arg(long)]
        json: String,
    },
    SetTaskPolicy {
        #[arg(long)]
        task: String,
        #[arg(long)]
        json: String,
    },
    SubmitCommand {
        #[arg(long = "type")]
        command_type: String,
        #[arg(long)]
        json: String,
        #[arg(long, default_value = "user")]
        requested_by: String,
    },
    ListCommands {
        #[arg(long, default_value_t = false)]
        all: bool,
    },
    GetCommand {
        #[arg(long)]
        id: String,
    },
    ProcessCommands {
        #[arg(long, default_value_t = 25)]
        limit: usize,
        #[arg(long, default_value = "controller-cli")]
        processor: String,
    },
    ServeApi {
        #[arg(long)]
        bind: Option<String>,
    },
    Service {
        #[arg(long)]
        bind: Option<String>,
        #[arg(long)]
        interval: Option<u64>,
    },

    /// Worktree management (M1: worktree pipeline)
    #[command(subcommand)]
    Worktree(WorktreeCmd),
}

#[derive(Subcommand)]
enum WorktreeCmd {
    /// Create a new worktree for a task off the project's default branch (or specified base).
    Create {
        #[arg(long)]
        task: String,
        #[arg(long)]
        branch: Option<String>,
        #[arg(long)]
        base: Option<String>,
    },
    /// List all controller-tracked worktrees.
    List {
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = false)]
        all: bool,
    },
    /// Remove a worktree (and its git_refs row).
    Remove {
        #[arg(long)]
        task: String,
        #[arg(long, default_value_t = false)]
        force: bool,
    },
    /// Show diff between a worktree's HEAD and its base ref.
    Diff {
        #[arg(long)]
        task: String,
        #[arg(long, default_value_t = false)]
        stat: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut cfg = ControllerConfig::load(cli.config.as_deref())?;
    cfg.apply_cli_overrides(cli.db.clone());
    std::env::set_var("AGENT_CONTROLLER_DB", cfg.db_path.display().to_string());
    std::env::set_var("AGENT_CONTROLLER_HERMES_COMMAND", &cfg.hermes_command);
    std::env::set_var(
        "AGENT_CONTROLLER_HERMES_ACCEPT_HOOKS",
        if cfg.hermes_accept_hooks {
            "true"
        } else {
            "false"
        },
    );
    if let Some(token) = &cfg.api_write_token {
        std::env::set_var("AGENT_CONTROLLER_API_WRITE_TOKEN", token);
    }
    if let Some(run_root) = &cfg.run_root {
        std::env::set_var("AGENT_CONTROLLER_RUN_ROOT", run_root.display().to_string());
    }
    if let Some(project_root) = &cfg.default_project_root {
        std::env::set_var(
            "AGENT_CONTROLLER_PROJECT_ROOT",
            project_root.display().to_string(),
        );
    }
    if std::env::var("RUST_LOG").is_err() {
        std::env::set_var("RUST_LOG", &cfg.log_level);
    }
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();
    let db_path = cfg.db_path.clone();
    match cli.command {
        Commands::InitDb => {
            let db = Database::open(&db_path)?;
            db.init_schema()?;
            println!("initialized {}", db_path.display());
        }
        Commands::ShowConfig => println_json(&cfg)?,
        Commands::Doctor => doctor(&db_path)?,
        Commands::CheckDb => {
            let db = open(&db_path)?;
            println!("integrity_check={}", db.check()?);
        }
        Commands::Backup { dest } => {
            let db = open(&db_path)?;
            db.backup_to(&dest)?;
            println!("backup written to {}", dest.display());
        }
        Commands::CreateProject {
            name,
            root,
            repo_url,
        } => {
            let db = open(&db_path)?;
            let p = db.create_project(&name, &root.display().to_string(), repo_url.as_deref())?;
            println_json(&p)?;
        }
        Commands::ListProjects => {
            let db = open(&db_path)?;
            println_json(&db.list_projects()?)?;
        }
        Commands::PauseProject { project } => {
            let db = open(&db_path)?;
            db.pause_project(&project)?;
            println!("paused {project}");
        }
        Commands::ResumeProject { project } => {
            let db = open(&db_path)?;
            db.resume_project(&project)?;
            println!("resumed {project}");
        }
        Commands::CreateFeature {
            project,
            name,
            summary,
            branch,
        } => {
            let db = open(&db_path)?;
            println_json(&db.create_feature(
                &project,
                &name,
                summary.as_deref(),
                branch.as_deref(),
            )?)?;
        }
        Commands::ListFeatures { project } => {
            let db = open(&db_path)?;
            println_json(&db.list_features(project.as_deref())?)?;
        }
        Commands::UpdateFeatureStatus { feature, status } => {
            let db = open(&db_path)?;
            db.update_feature_status(&feature, &status)?;
            println!("feature updated");
        }
        Commands::InitRepo { project } => {
            let db = open(&db_path)?;
            let p = db.get_project_by_name_or_id(&project)?;
            git_ops::init_repo(std::path::Path::new(&p.root_path))?;
            db.record_git_ref(
                &p.id,
                None,
                &p.default_branch,
                git_ops::current_head(std::path::Path::new(&p.root_path))?.as_deref(),
            )?;
            println!("repo initialized at {}", p.root_path);
        }
        Commands::CreateFeatureBranch {
            project,
            feature,
            branch,
        } => {
            let db = open(&db_path)?;
            let p = db.get_project_by_name_or_id(&project)?;
            let f = db.get_feature_by_name_or_id(&p.id, &feature)?;
            let b = branch
                .or(f.branch_name)
                .unwrap_or_else(|| format!("feature/{}", f.name.replace(' ', "-").to_lowercase()));
            git_ops::create_branch(std::path::Path::new(&p.root_path), &b)?;
            db.record_git_ref(
                &p.id,
                Some(&f.id),
                &b,
                git_ops::current_head(std::path::Path::new(&p.root_path))?.as_deref(),
            )?;
            println!("created branch {b}");
        }
        Commands::RecordTaskCommit {
            task,
            commit,
            branch,
        } => {
            let db = open(&db_path)?;
            db.record_task_commit(&task, &commit, &branch)?;
            println!("recorded commit");
        }
        Commands::MergeFeature { project, feature } => {
            let db = open(&db_path)?;
            let p = db.get_project_by_name_or_id(&project)?;
            let f = db.get_feature_by_name_or_id(&p.id, &feature)?;
            let branch = f
                .branch_name
                .ok_or_else(|| anyhow::anyhow!("feature has no branch_name"))?;
            let root = std::path::Path::new(&p.root_path);
            if !git_ops::is_clean(root)? {
                anyhow::bail!("working tree is not clean; refusing merge");
            }
            git_ops::merge_no_ff(root, &branch)?;
            db.update_feature_status(&f.id, "merged")?;
            println!("merged {branch}");
        }
        Commands::RegisterAgent {
            name,
            specialty,
            adapter,
            command_template,
            capabilities,
        } => {
            let db = open(&db_path)?;
            println_json(&db.register_agent(
                &name,
                &specialty,
                &adapter,
                command_template.as_deref(),
                &capabilities,
            )?)?;
        }
        Commands::ListAgents => {
            let db = open(&db_path)?;
            println_json(&db.list_agents()?)?;
        }
        Commands::AgentHealth { agent } => {
            let db = open(&db_path)?;
            let a = db.get_agent(&agent).or_else(|_| {
                db.list_agents()?
                    .into_iter()
                    .find(|x| x.name == agent)
                    .ok_or_else(|| anyhow::anyhow!("agent not found"))
            })?;
            let adapter = agents::adapter_for(&a);
            println!("{}", adapter.health_check(&a).await?);
        }
        Commands::CreateTask {
            project,
            feature,
            title,
            summary,
            specialty,
            risk,
            prompt,
            acceptance_criteria,
            stage,
            priority,
        } => {
            let db = open(&db_path)?;
            let risk = RiskLevel::from_str(&risk)?;
            println_json(&db.create_task(
                &project,
                feature.as_deref(),
                &title,
                &summary,
                &specialty,
                risk,
                &prompt,
                &acceptance_criteria,
                &stage,
                priority,
            )?)?;
        }
        Commands::AddDependency {
            task,
            depends_on,
            dependency_type,
        } => {
            let db = open(&db_path)?;
            db.add_dependency(&task, &depends_on, &dependency_type)?;
            println!("dependency added");
        }
        Commands::ListTasks => {
            let db = open(&db_path)?;
            println_json(&db.list_tasks()?)?;
        }
        Commands::CancelTask { task } => {
            let db = open(&db_path)?;
            db.cancel_task(&task)?;
            println!("cancelled");
        }
        Commands::RetryTask { task, reason } => {
            let db = open(&db_path)?;
            db.retry_task(&task, reason.as_deref())?;
            println!("retry queued");
        }
        Commands::RunOnce => {
            let did = dispatcher::run_once(&db_path, &cfg.controller_id).await?;
            println!("did_work={did}");
        }
        Commands::Run { interval } => {
            dispatcher::run_loop(&db_path, &cfg.controller_id, cfg.poll_interval(interval)).await?
        }
        Commands::RecoverExpiredLeases => {
            let db = open(&db_path)?;
            println!("recovered={}", db.recover_expired_leases()?);
        }
        Commands::Events { limit } => {
            let db = open(&db_path)?;
            println_json(&db.recent_events(limit)?)?;
        }
        Commands::ListApprovals { all } => {
            let db = open(&db_path)?;
            println_json(&db.list_approvals(all)?)?;
        }
        Commands::DecideApproval {
            id,
            decision,
            by,
            note,
        } => {
            let db = open(&db_path)?;
            db.decide_approval(&id, &decision, &by, note.as_deref())?;
            println!("approval decided");
        }
        Commands::ListNotifications { all } => {
            let db = open(&db_path)?;
            println_json(&db.pending_notifications(all)?)?;
        }
        Commands::ProcessNotifications => {
            let db = open(&db_path)?;
            for (id, channel, recipient, body) in db.pending_notifications(false)? {
                println!("[{channel}] to {recipient}: {body}");
                db.mark_notification_sent(&id)?;
            }
        }
        Commands::SetProjectPolicy { project, json } => {
            let db = open(&db_path)?;
            let p: SecurityPolicy = serde_json::from_str(&json)?;
            db.set_project_policy(&project, &p)?;
            println!("project policy set");
        }
        Commands::SetTaskPolicy { task, json } => {
            let db = open(&db_path)?;
            let p: SecurityPolicy = serde_json::from_str(&json)?;
            db.set_task_policy(&task, &p)?;
            println!("task policy set");
        }
        Commands::SubmitCommand {
            command_type,
            json,
            requested_by,
        } => {
            let db = open(&db_path)?;
            let payload: serde_json::Value = serde_json::from_str(&json)?;
            println_json(&db.enqueue_command(&command_type, &payload, &requested_by)?)?;
        }
        Commands::ListCommands { all } => {
            let db = open(&db_path)?;
            println_json(&db.list_commands(all)?)?;
        }
        Commands::GetCommand { id } => {
            let db = open(&db_path)?;
            println_json(&db.get_command(&id)?)?;
        }
        Commands::ProcessCommands { limit, processor } => {
            let n = commands::process_pending(&db_path, &processor, limit)?;
            println!("processed_commands={n}");
        }
        Commands::ServeApi { bind } => api::serve(db_path.clone(), cfg.api_bind(bind)).await?,
        Commands::Service { bind, interval } => {
            let db_for_api = db_path.clone();
            let bind = cfg.api_bind(bind);
            let interval = cfg.poll_interval(interval);
            tokio::select! {
                r = api::serve(db_for_api, bind) => r?,
                r = dispatcher::run_loop(&db_path,&cfg.controller_id,interval) => r?,
            }
        }
        Commands::Worktree(sub) => {
            let db = open(&db_path)?;
            // state_dir = directory containing the controller DB
            let state_dir = db_path
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            match sub {
                WorktreeCmd::Create { task, branch, base } => {
                    let t = db.get_task(&task)?;
                    let proj = db.get_project_by_id(&t.project_id)?;
                    let repo = std::path::PathBuf::from(&proj.root_path);
                    let base_ref = base.unwrap_or(proj.default_branch.clone());
                    let branch_name = branch.unwrap_or_else(|| format!("task/{}", t.id));
                    // Always use absolute paths for worktree storage so they don't
                    // resolve against the git command's cwd (project root).
                    let abs_state_dir =
                        std::fs::canonicalize(&state_dir).unwrap_or(state_dir.clone());
                    let wt_path = git_ops::worktree_path_for_task(&abs_state_dir, &t.id);
                    let repo_lock = git_ops::lock_for_repo(&repo);
                    let _repo_guard = repo_lock.lock().expect("worktree repo lock poisoned");
                    let created = git_ops::add_worktree(&repo, &wt_path, &branch_name, &base_ref)?;
                    let wt_str = created.path.to_string_lossy().to_string();
                    let id = db.create_worktree_ref(
                        &proj.id,
                        t.feature_id.as_deref(),
                        &t.id,
                        &created.branch,
                        &wt_str,
                        &created.base_ref,
                        &created.base_commit,
                    )?;
                    println_json(&serde_json::json!({
                        "git_ref_id": id,
                        "task_id": t.id,
                        "branch": created.branch,
                        "worktree_path": wt_str,
                        "base_ref": created.base_ref,
                        "base_commit": created.base_commit,
                    }))?;
                }
                WorktreeCmd::List { project, all } => {
                    let rows = db.list_worktree_refs(project.as_deref(), !all)?;
                    println_json(&rows)?;
                }
                WorktreeCmd::Remove { task, force } => {
                    let row = db
                        .get_worktree_ref_for_task(&task)?
                        .ok_or_else(|| anyhow::anyhow!("no worktree git_ref for task {task}"))?;
                    let proj = db.get_project_by_id(&row.project_id)?;
                    if let Some(wt) = row.worktree_path.as_deref() {
                        let repo = std::path::Path::new(&proj.root_path);
                        let repo_lock = git_ops::lock_for_repo(repo);
                        let _repo_guard = repo_lock.lock().expect("worktree repo lock poisoned");
                        git_ops::remove_worktree(repo, std::path::Path::new(wt), force)?;
                    }
                    db.update_worktree_ref(&row.id, None, Some("abandoned"))?;
                    println_json(&serde_json::json!({"removed": row.id, "task_id": task}))?;
                }
                WorktreeCmd::Diff { task, stat } => {
                    let row = db
                        .get_worktree_ref_for_task(&task)?
                        .ok_or_else(|| anyhow::anyhow!("no worktree git_ref for task {task}"))?;
                    let wt = row
                        .worktree_path
                        .as_deref()
                        .ok_or_else(|| anyhow::anyhow!("git_ref has no worktree_path"))?;
                    let base = row.base_ref.as_deref().unwrap_or("HEAD");
                    let out = if stat {
                        git_ops::worktree_diff_stat(std::path::Path::new(wt), base)?
                    } else {
                        git_ops::worktree_diff(std::path::Path::new(wt), base)?
                    };
                    print!("{out}");
                }
            }
        }
    };
    Ok(())
}
fn open(path: &PathBuf) -> Result<Database> {
    let db = Database::open(path)?;
    db.init_schema()?;
    Ok(db)
}
fn println_json<T: serde::Serialize>(v: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}
fn doctor(path: &PathBuf) -> Result<()> {
    let db = Database::open(path)?;
    db.init_schema()?;
    let hermes_bin =
        std::env::var("AGENT_CONTROLLER_HERMES_COMMAND").unwrap_or_else(|_| "hermes".into());
    println!("db: ok ({})", path.display());
    println!("integrity: {}", db.check()?);
    println!(
        "git: {}",
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok()
        {
            "ok"
        } else {
            "missing"
        }
    );
    println!(
        "hermes: {} ({})",
        if std::process::Command::new(&hermes_bin)
            .arg("--help")
            .output()
            .is_ok()
        {
            "ok"
        } else {
            "missing or not executable"
        },
        hermes_bin
    );
    Ok(())
}
