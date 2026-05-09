use agent_controller::{db::Database, dispatcher, models::RiskLevel};

#[tokio::test]
async fn completed_review_task_completes_parent_task() {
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
            "Implementation task",
            "Summary",
            "coder",
            RiskLevel::Low,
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
    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();

    let db = Database::open(&db_path).unwrap();
    let tasks = db.list_tasks().unwrap();
    let parent = tasks
        .iter()
        .find(|t| t.title == "Implementation task")
        .unwrap();
    let review = tasks
        .iter()
        .find(|t| t.title == "Review: Implementation task")
        .unwrap();

    assert_eq!(parent.status.to_string(), "completed");
    assert_eq!(review.status.to_string(), "completed");
}
