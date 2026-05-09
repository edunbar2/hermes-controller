use crate::models::*;
use anyhow::Result;
use async_trait::async_trait;

pub mod hermes;
pub mod mock;
pub mod process;

#[async_trait]
pub trait AgentAdapter: Send + Sync {
    async fn invoke(&self, unit: &DispatchUnit) -> Result<AgentResult>;
    async fn health_check(&self, agent: &Agent) -> Result<String>;
}

pub fn adapter_for(agent: &Agent) -> Box<dyn AgentAdapter> {
    match agent.adapter.as_str() {
        "hermes" => Box::new(hermes::HermesAdapter),
        "process" | "external" => Box::new(process::ProcessAdapter),
        _ => Box::new(mock::MockAdapter),
    }
}
