use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    env,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ControllerConfig {
    pub db_path: PathBuf,
    pub api_bind: String,
    pub poll_interval_seconds: u64,
    pub controller_id: String,
    pub log_level: String,
    pub hermes_command: String,
    pub hermes_accept_hooks: bool,
    pub api_write_token: Option<String>,
    pub default_project_root: Option<PathBuf>,
    pub run_root: Option<PathBuf>,
}

impl Default for ControllerConfig {
    fn default() -> Self {
        Self {
            db_path: PathBuf::from("controller.db"),
            api_bind: "127.0.0.1:18731".into(),
            poll_interval_seconds: 10,
            controller_id: "controller".into(),
            log_level: "info".into(),
            hermes_command: "hermes".into(),
            hermes_accept_hooks: false,
            api_write_token: None,
            default_project_root: None,
            run_root: None,
        }
    }
}

impl ControllerConfig {
    pub fn load(explicit_path: Option<&Path>) -> Result<Self> {
        let loaded_path = config_path(explicit_path);
        let mut cfg = if let Some(path) = loaded_path.as_ref() {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read config file {}", path.display()))?;
            let mut cfg: ControllerConfig = toml::from_str(&raw)
                .with_context(|| format!("failed to parse config file {}", path.display()))?;
            cfg.resolve_relative_paths(path.parent().unwrap_or_else(|| Path::new(".")))?;
            cfg
        } else {
            ControllerConfig::default()
        };
        cfg.apply_env_overrides()?;
        Ok(cfg)
    }

    pub fn apply_cli_overrides(&mut self, db: Option<PathBuf>) {
        if let Some(db) = db {
            self.db_path = db;
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
    pub fn api_bind(&self, cli_bind: Option<String>) -> String {
        cli_bind.unwrap_or_else(|| self.api_bind.clone())
    }
    pub fn poll_interval(&self, cli_interval: Option<u64>) -> u64 {
        cli_interval.unwrap_or(self.poll_interval_seconds)
    }

    fn resolve_relative_paths(&mut self, base: &Path) -> Result<()> {
        self.db_path = absolutize_from(base, &self.db_path)?;
        if let Some(p) = self.default_project_root.take() {
            self.default_project_root = Some(absolutize_from(base, &p)?);
        }
        if let Some(p) = self.run_root.take() {
            self.run_root = Some(absolutize_from(base, &p)?);
        }
        Ok(())
    }

    fn apply_env_overrides(&mut self) -> Result<()> {
        if let Ok(v) = env::var("AGENT_CONTROLLER_DB") {
            self.db_path = PathBuf::from(v);
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_API_BIND") {
            self.api_bind = v;
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_POLL_INTERVAL") {
            self.poll_interval_seconds = v
                .parse()
                .context("AGENT_CONTROLLER_POLL_INTERVAL must be an integer")?;
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_ID") {
            self.controller_id = v;
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_LOG_LEVEL") {
            self.log_level = v;
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_HERMES_COMMAND") {
            self.hermes_command = v;
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_HERMES_ACCEPT_HOOKS") {
            self.hermes_accept_hooks = matches!(v.as_str(), "1" | "true" | "yes" | "on");
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_API_WRITE_TOKEN") {
            self.api_write_token = Some(v);
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_PROJECT_ROOT") {
            self.default_project_root = Some(PathBuf::from(v));
        }
        if let Ok(v) = env::var("AGENT_CONTROLLER_RUN_ROOT") {
            self.run_root = Some(PathBuf::from(v));
        }
        Ok(())
    }
}

pub fn config_path(explicit_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit_path {
        return Some(path.to_path_buf());
    }
    if let Ok(path) = env::var("AGENT_CONTROLLER_CONFIG") {
        return Some(PathBuf::from(path));
    }
    let candidates = [
        PathBuf::from("agent-controller.toml"),
        PathBuf::from("config/agent-controller.toml"),
        PathBuf::from("/etc/agent-controller/config.toml"),
    ];
    candidates.into_iter().find(|p| p.exists())
}

fn absolutize_from(base: &Path, path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    Ok(base.join(path))
}
