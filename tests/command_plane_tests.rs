use agent_controller::{commands, db::Database};

#[test]
fn command_plane_creates_task() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("controller.db");
    let db = Database::open(&db_path).unwrap();
    db.init_schema().unwrap();
    db.create_project("Smoke", dir.path().to_str().unwrap(), None)
        .unwrap();
    db.register_agent("mock-coder", "coder", "mock", None, &[])
        .unwrap();
    let payload = serde_json::json!({
        "project":"Smoke",
        "title":"Command task",
        "summary":"Created through command inbox",
        "specialty":"coder",
        "risk":"low",
        "prompt":"Do the work."
    });
    let cmd = db.enqueue_command("task.create", &payload, "test").unwrap();
    assert_eq!(cmd.status, "pending");
    drop(db);
    let processed = commands::process_pending(&db_path, "test-worker", 10).unwrap();
    assert_eq!(processed, 1);
    let db = Database::open(&db_path).unwrap();
    assert_eq!(db.list_tasks().unwrap().len(), 1);
    assert_eq!(db.get_command(&cmd.id).unwrap().status, "completed");
}
