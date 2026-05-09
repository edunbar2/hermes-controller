use agent_controller::db::Database;
use rusqlite::Connection;
use std::collections::BTreeSet;

fn columns(conn: &Connection, table: &str) -> BTreeSet<String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .expect("prepare table info");
    stmt.query_map([], |row| row.get::<_, String>(1))
        .expect("query columns")
        .collect::<rusqlite::Result<BTreeSet<_>>>()
        .expect("collect columns")
}

#[test]
fn fresh_init_schema_contains_current_controller_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("controller.db");
    let db = Database::open(&db_path).unwrap();
    db.init_schema().unwrap();
    assert_eq!(db.check().unwrap(), "ok");
    drop(db);

    let conn = Connection::open(&db_path).unwrap();
    let tables: BTreeSet<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();

    for table in [
        "projects",
        "features",
        "agents",
        "tasks",
        "task_attempts",
        "events",
        "artifacts",
        "file_changes",
        "reviews",
        "approval_requests",
        "notification_outbox",
        "git_refs",
        "task_commits",
        "project_policies",
        "task_policies",
        "command_audit",
        "settings",
        "controller_commands",
    ] {
        assert!(tables.contains(table), "missing table {table}");
    }

    let task_cols = columns(&conn, "tasks");
    for col in [
        "feature_id",
        "dispatch_approved_at",
        "completion_approved_at",
        "leased_by",
        "lease_expires_at",
        "heartbeat_at",
    ] {
        assert!(task_cols.contains(col), "missing tasks.{col}");
    }

    let git_ref_cols = columns(&conn, "git_refs");
    for col in [
        "feature_id",
        "task_id",
        "branch_name",
        "worktree_path",
        "base_ref",
        "base_commit",
        "head_commit",
        "status",
    ] {
        assert!(git_ref_cols.contains(col), "missing git_refs.{col}");
    }

    conn.query_row("SELECT COUNT(*) FROM task_board_view", [], |_| Ok(()))
        .expect("task_board_view should exist and query cleanly");
    conn.query_row("SELECT COUNT(*) FROM approval_queue_view", [], |_| Ok(()))
        .expect("approval_queue_view should exist and query cleanly");
    conn.query_row(
        "SELECT COUNT(*) FROM controller_command_queue_view",
        [],
        |_| Ok(()),
    )
    .expect("controller_command_queue_view should exist and query cleanly");
}
