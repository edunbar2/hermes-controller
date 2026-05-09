use agent_controller::{db::Database, models::RiskLevel};

#[test]
fn db_smoke_project_agent_task() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("controller.db");
    let db = Database::open(&db_path).unwrap();
    db.init_schema().unwrap();
    let project = db
        .create_project("Smoke", dir.path().to_str().unwrap(), None)
        .unwrap();
    let _agent = db
        .register_agent("mock-coder", "coder", "mock", None, &[])
        .unwrap();
    let task = db
        .create_task(
            &project.id,
            None,
            "Task",
            "Summary",
            "coder",
            RiskLevel::Low,
            "Prompt",
            "Acceptance",
            "implementation",
            0,
        )
        .unwrap();
    assert_eq!(task.status.to_string(), "queued");
    assert_eq!(db.list_tasks().unwrap().len(), 1);
}
