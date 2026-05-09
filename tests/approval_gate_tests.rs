use agent_controller::{
    db::Database,
    dispatcher,
    models::{RiskLevel, TaskStatus},
};

#[tokio::test]
async fn high_risk_dispatch_approval_is_durable_and_completion_gate_is_separate() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("controller.db");

    {
        let db = Database::open(&db_path).unwrap();
        db.init_schema().unwrap();
        let project = db
            .create_project("Smoke", dir.path().to_str().unwrap(), None)
            .unwrap();
        db.register_agent("mock-coder", "coder", "mock", None, &[])
            .unwrap();
        db.register_agent("orchestrator", "orchestrator", "mock", None, &[])
            .unwrap();
        db.create_task(
            &project.id,
            None,
            "High risk implementation",
            "Summary",
            "coder",
            RiskLevel::High,
            "Prompt",
            "Acceptance",
            "implementation",
            0,
        )
        .unwrap();
    }

    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();

    let db = Database::open(&db_path).unwrap();
    let task = db
        .list_tasks()
        .unwrap()
        .into_iter()
        .find(|t| t.title == "High risk implementation")
        .unwrap();
    assert_eq!(task.status, TaskStatus::HumanReviewRequired);
    assert!(task.dispatch_approved_at.is_none());
    let approval = db
        .list_approvals(false)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    db.decide_approval(
        &approval.id,
        "approve",
        "test",
        Some("approved dispatch once"),
    )
    .unwrap();
    let approved_task = db.get_task(&task.id).unwrap();
    assert_eq!(approved_task.status, TaskStatus::Queued);
    assert!(approved_task.dispatch_approved_at.is_some());

    drop(db);
    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();

    let db = Database::open(&db_path).unwrap();
    let after_dispatch = db.get_task(&task.id).unwrap();
    assert_eq!(after_dispatch.status, TaskStatus::HumanReviewRequired);
    assert!(after_dispatch.dispatch_approved_at.is_some());
    assert!(after_dispatch.completion_approved_at.is_none());
    assert_eq!(db.list_approvals(false).unwrap().len(), 1);
}
