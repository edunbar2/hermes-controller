use crate::db::Database;
use crate::models::*;
use anyhow::Result;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use std::{net::SocketAddr, path::PathBuf};

#[derive(Clone)]
struct ApiState {
    db_path: PathBuf,
}
#[derive(Deserialize)]
struct Limit {
    limit: Option<i64>,
}
#[derive(Deserialize)]
struct CommandListQuery {
    all: Option<bool>,
}
#[derive(Deserialize)]
struct SubmitCommandRequest {
    command_type: String,
    payload: serde_json::Value,
    requested_by: Option<String>,
}
#[derive(Deserialize)]
struct DecideApprovalRequest {
    decision: String,
    by: Option<String>,
    note: Option<String>,
}

pub async fn serve(db_path: PathBuf, bind: String) -> Result<()> {
    let state = ApiState { db_path };
    let app = Router::new()
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status":"ok"})) }),
        )
        .route("/projects", get(projects))
        .route("/projects/:id/pause", post(pause_project))
        .route("/projects/:id/resume", post(resume_project))
        .route("/tasks", get(tasks).post(create_task_command))
        .route("/tasks/:id", get(task))
        .route("/tasks/:id/cancel", post(cancel_task))
        .route("/agents", get(agents))
        .route("/approvals", get(approvals))
        .route("/approvals/:id/decide", post(decide_approval))
        .route("/events", get(events))
        .route("/commands", get(commands).post(submit_command))
        .route("/commands/:id", get(command))
        .with_state(state);
    let addr: SocketAddr = bind.parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

fn open_api_db(s: &ApiState) -> Result<Database> {
    let db = Database::open(&s.db_path)?;
    db.init_schema()?;
    Ok(db)
}
fn ok<T: serde::Serialize>(value: T) -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::OK, Json(serde_json::json!(value)))
}
fn err(e: anyhow::Error) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({"error":e.to_string()})),
    )
}
fn unauthorized(msg: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({"error":msg})),
    )
}
fn authorize_write(headers: &HeaderMap) -> Result<()> {
    if let Ok(expected) = std::env::var("AGENT_CONTROLLER_API_WRITE_TOKEN") {
        let got = headers
            .get("x-agent-controller-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if got != expected {
            anyhow::bail!("missing or invalid x-agent-controller-token");
        }
    }
    Ok(())
}

async fn projects(State(s): State<ApiState>) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.list_projects()) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn tasks(State(s): State<ApiState>) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.list_tasks()) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn agents(State(s): State<ApiState>) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.list_agents()) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn approvals(State(s): State<ApiState>) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.list_approvals(true)) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn events(State(s): State<ApiState>, Query(q): Query<Limit>) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.recent_events(q.limit.unwrap_or(50))) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn task(State(s): State<ApiState>, Path(id): Path<String>) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.get_task(&id)) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn commands(
    State(s): State<ApiState>,
    Query(q): Query<CommandListQuery>,
) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.list_commands(q.all.unwrap_or(false))) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn command(State(s): State<ApiState>, Path(id): Path<String>) -> impl IntoResponse {
    match open_api_db(&s).and_then(|db| db.get_command(&id)) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

async fn submit_command(
    State(s): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<SubmitCommandRequest>,
) -> impl IntoResponse {
    if let Err(e) = authorize_write(&headers) {
        return unauthorized(&e.to_string());
    }
    match open_api_db(&s).and_then(|db| {
        db.enqueue_command(
            &req.command_type,
            &req.payload,
            req.requested_by.as_deref().unwrap_or("dashboard"),
        )
    }) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

async fn create_task_command(
    State(s): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<CreateTaskCommandPayload>,
) -> impl IntoResponse {
    if let Err(e) = authorize_write(&headers) {
        return unauthorized(&e.to_string());
    }
    let payload = match serde_json::to_value(req) {
        Ok(v) => v,
        Err(e) => return err(e.into()),
    };
    match open_api_db(&s).and_then(|db| db.enqueue_command("task.create", &payload, "dashboard")) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

async fn decide_approval(
    State(s): State<ApiState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut req): Json<DecideApprovalRequest>,
) -> impl IntoResponse {
    if let Err(e) = authorize_write(&headers) {
        return unauthorized(&e.to_string());
    }
    let payload = serde_json::json!({"approval_id":id,"decision":req.decision,"by":req.by.take().unwrap_or_else(||"dashboard".into()),"note":req.note});
    match open_api_db(&s)
        .and_then(|db| db.enqueue_command("approval.decide", &payload, "dashboard"))
    {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

async fn pause_project(
    State(s): State<ApiState>,
    headers: HeaderMap,
    Path(project): Path<String>,
) -> impl IntoResponse {
    if let Err(e) = authorize_write(&headers) {
        return unauthorized(&e.to_string());
    }
    let payload = serde_json::json!({"project":project});
    match open_api_db(&s).and_then(|db| db.enqueue_command("project.pause", &payload, "dashboard"))
    {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn resume_project(
    State(s): State<ApiState>,
    headers: HeaderMap,
    Path(project): Path<String>,
) -> impl IntoResponse {
    if let Err(e) = authorize_write(&headers) {
        return unauthorized(&e.to_string());
    }
    let payload = serde_json::json!({"project":project});
    match open_api_db(&s).and_then(|db| db.enqueue_command("project.resume", &payload, "dashboard"))
    {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
async fn cancel_task(
    State(s): State<ApiState>,
    headers: HeaderMap,
    Path(task): Path<String>,
) -> impl IntoResponse {
    if let Err(e) = authorize_write(&headers) {
        return unauthorized(&e.to_string());
    }
    let payload = serde_json::json!({"task":task});
    match open_api_db(&s).and_then(|db| db.enqueue_command("task.cancel", &payload, "dashboard")) {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}
