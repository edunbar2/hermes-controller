use agent_controller::{
    db::Database,
    dispatcher, git_ops,
    models::{RiskLevel, TaskStatus},
};
use std::fs;

fn seed_repo(root: &std::path::Path) {
    fs::create_dir_all(root).unwrap();
    git_ops::run_git(root, &["init", "-q", "-b", "main"]).unwrap();
    git_ops::run_git(root, &["config", "user.email", "test@test.local"]).unwrap();
    git_ops::run_git(root, &["config", "user.name", "tester"]).unwrap();
    fs::write(root.join("README.md"), "hello\n").unwrap();
    git_ops::run_git(root, &["add", "."]).unwrap();
    git_ops::run_git(root, &["commit", "-q", "-m", "init"]).unwrap();
}

#[tokio::test]
async fn coder_task_runs_in_worktree_captures_diff_and_merges_after_review() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("state").join("controller.db");
    let repo = dir.path().join("repo");
    seed_repo(&repo);

    {
        let db = Database::open(&db_path).unwrap();
        db.init_schema().unwrap();
        let project = db
            .create_project("Smoke", repo.to_str().unwrap(), None)
            .unwrap();
        let feature = db
            .create_feature(
                &project.id,
                "Worktree Pipeline",
                None,
                Some("feature/worktree-pipeline"),
            )
            .unwrap();
        db.register_agent(
            "writer",
            "coder",
            "process",
            Some("printf 'from isolated worktree\\n' > change.txt; printf '{\"status\":\"success\",\"summary\":\"changed file\"}'"),
            &[],
        ).unwrap();
        db.register_agent("orchestrator", "orchestrator", "mock", None, &[])
            .unwrap();
        db.create_task(
            &project.id,
            Some(&feature.id),
            "Write isolated change",
            "Summary",
            "coder",
            RiskLevel::Low,
            "Create change.txt",
            "change.txt is created through the task worktree",
            "implementation",
            0,
        )
        .unwrap();
    }

    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();

    let db = Database::open(&db_path).unwrap();
    let tasks = db.list_tasks().unwrap();
    let parent = tasks
        .iter()
        .find(|t| t.title == "Write isolated change")
        .unwrap();
    assert_eq!(parent.status, TaskStatus::ReviewQueued);
    let wt_ref = db
        .get_worktree_ref_for_task(&parent.id)
        .unwrap()
        .expect("worktree ref should be recorded");
    let wt_path = std::path::PathBuf::from(wt_ref.worktree_path.as_deref().unwrap());
    assert!(
        wt_path.join("change.txt").exists(),
        "agent should write inside the task worktree"
    );
    assert!(
        !repo.join("change.txt").exists(),
        "project root should not be mutated before approval merge"
    );
    let diff_paths: Vec<_> = fs::read_dir(db_path.parent().unwrap().join("runs").join(&parent.id))
        .unwrap()
        .flat_map(|attempt| fs::read_dir(attempt.unwrap().path()).unwrap())
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name() == "agent.diff")
        .map(|entry| entry.path())
        .collect();
    assert_eq!(
        diff_paths.len(),
        1,
        "dispatcher should capture agent.diff for review"
    );
    let diff_text = fs::read_to_string(&diff_paths[0]).unwrap();
    assert!(
        diff_text.contains("change.txt"),
        "agent.diff should include untracked file changes"
    );

    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();

    let db = Database::open(&db_path).unwrap();
    let completed = db.get_task(&parent.id).unwrap();
    assert_eq!(completed.status, TaskStatus::Completed);
    let merged_ref = db.get_worktree_ref_for_task(&parent.id).unwrap().unwrap();
    assert_eq!(merged_ref.status, "merged");
    assert!(
        !wt_path.exists(),
        "merged task worktree should be garbage-collected after approval"
    );
    assert!(
        repo.join("change.txt").exists(),
        "approved worktree should be squash-merged into the feature branch"
    );
    let feature = db.list_features(Some("Smoke")).unwrap().pop().unwrap();
    assert_eq!(feature.merge_status, "ready_for_pr");
    let branch = git_ops::run_git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap();
    assert_eq!(branch, "feature/worktree-pipeline");
}

#[tokio::test]
async fn two_isolated_coder_tasks_merge_cleanly_into_one_feature_branch() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("state").join("controller.db");
    let repo = dir.path().join("repo");
    seed_repo(&repo);

    let (task_a_id, task_b_id);
    {
        let db = Database::open(&db_path).unwrap();
        db.init_schema().unwrap();
        let project = db
            .create_project("Smoke", repo.to_str().unwrap(), None)
            .unwrap();
        let feature = db
            .create_feature(
                &project.id,
                "Parallel Worktree Pipeline",
                None,
                Some("feature/parallel-worktree-pipeline"),
            )
            .unwrap();
        db.register_agent(
            "writer",
            "coder",
            "process",
            Some("printf '{task_id}\n' > {task_id}.txt; printf '{\"status\":\"success\",\"summary\":\"changed {task_id}\"}'"),
            &[],
        )
        .unwrap();
        let task_a = db
            .create_task(
                &project.id,
                Some(&feature.id),
                "Write isolated change A",
                "Summary",
                "coder",
                RiskLevel::Low,
                "Create task A file",
                "task A file is created through the task worktree",
                "implementation",
                0,
            )
            .unwrap();
        let task_b = db
            .create_task(
                &project.id,
                Some(&feature.id),
                "Write isolated change B",
                "Summary",
                "coder",
                RiskLevel::Low,
                "Create task B file",
                "task B file is created through the task worktree",
                "implementation",
                0,
            )
            .unwrap();
        task_a_id = task_a.id;
        task_b_id = task_b.id;
    }

    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();
    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();

    {
        let db = Database::open(&db_path).unwrap();
        assert_eq!(
            db.get_task(&task_a_id).unwrap().status,
            TaskStatus::ReviewQueued
        );
        assert_eq!(
            db.get_task(&task_b_id).unwrap().status,
            TaskStatus::ReviewQueued
        );
        assert!(db
            .list_worktree_refs(Some("Smoke"), true)
            .unwrap()
            .iter()
            .all(|r| r.status == "active"));
        db.register_agent("orchestrator", "orchestrator", "mock", None, &[])
            .unwrap();
    }

    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();
    dispatcher::run_once(&db_path, "test-controller")
        .await
        .unwrap();

    let db = Database::open(&db_path).unwrap();
    assert_eq!(
        db.get_task(&task_a_id).unwrap().status,
        TaskStatus::Completed
    );
    assert_eq!(
        db.get_task(&task_b_id).unwrap().status,
        TaskStatus::Completed
    );
    assert!(repo.join(format!("{task_a_id}.txt")).exists());
    assert!(repo.join(format!("{task_b_id}.txt")).exists());
    let refs = db.list_worktree_refs(Some("Smoke"), true).unwrap();
    assert!(
        refs.is_empty(),
        "no active worktree refs should remain after GC"
    );
    let all_refs = db.list_worktree_refs(Some("Smoke"), false).unwrap();
    assert_eq!(all_refs.len(), 2);
    assert!(all_refs.iter().all(|r| r.status == "merged"));
    let feature = db.list_features(Some("Smoke")).unwrap().pop().unwrap();
    assert_eq!(feature.merge_status, "ready_for_pr");
}
