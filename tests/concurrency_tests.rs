use agent_controller::{
    db::Database,
    models::{RiskLevel, TaskStatus},
};

#[test]
fn one_active_task_per_agent_is_enforced_by_lease_selection() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("controller.db");
    let db = Database::open(&db_path).unwrap();
    db.init_schema().unwrap();
    let project = db
        .create_project("Smoke", dir.path().to_str().unwrap(), None)
        .unwrap();
    db.register_agent("mock-coder", "coder", "mock", None, &[])
        .unwrap();
    db.create_task(
        &project.id,
        None,
        "Task 1",
        "Summary",
        "coder",
        RiskLevel::Low,
        "Prompt",
        "Acceptance",
        "implementation",
        0,
    )
    .unwrap();
    db.create_task(
        &project.id,
        None,
        "Task 2",
        "Summary",
        "coder",
        RiskLevel::Low,
        "Prompt",
        "Acceptance",
        "implementation",
        0,
    )
    .unwrap();

    let first = db.lease_next("test-controller").unwrap().unwrap();
    assert_eq!(first.task.status, TaskStatus::Leased);
    let second = db.lease_next("test-controller").unwrap();
    assert!(
        second.is_none(),
        "second task should not lease while the only coder agent is active"
    );
}
