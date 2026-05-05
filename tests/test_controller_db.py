"""Tests for Hermes Controller v1 — controller_db module."""

from __future__ import annotations

import os
import tempfile
from pathlib import Path

import pytest

import hermes_cli.controller_db as db
from hermes_cli.constants import get_controller_root


@pytest.fixture
def tmp_db(tmp_path: Path) -> Path:
    """Return a path for a temporary controller DB."""
    return tmp_path / "test.db"


def _set_tmp_db(db_path: Path) -> None:
    """Set the HERMES_CONTROLLER_DB env var to point to a temp DB."""
    os.environ["HERMES_CONTROLLER_DB"] = str(db_path)


def _clear_tmp_db() -> None:
    """Clear the HERMES_CONTROLLER_DB env var."""
    os.environ.pop("HERMES_CONTROLLER_DB", None)


@pytest.fixture
def conn(tmp_db: Path):
    """Initialize DB with temp path and yield the path for tests."""
    _set_tmp_db(tmp_db)
    db.init_db(tmp_db)
    try:
        yield tmp_db
    finally:
        _clear_tmp_db()


# ---- Step 1: self-contained constants ----

def test_constants_module_is_self_contained() -> None:
    """The controller module should not depend on hermes_constants."""
    import importlib
    import hermes_cli.controller_db  # noqa: F401
    importlib.reload(hermes_cli.controller_db)


def test_get_controller_root_returns_home() -> None:
    """Root should be ~/.hermes when no env var is set."""
    if "HERMES_CONTROLLER_ROOT" in os.environ:
        del os.environ["HERMES_CONTROLLER_ROOT"]
    root = get_controller_root()
    assert root == Path.home() / ".hermes"


def test_get_controller_root_env_override() -> None:
    """Root should respect HERMES_CONTROLLER_ROOT env var."""
    os.environ["HERMES_CONTROLLER_ROOT"] = "/custom/path"
    try:
        root = get_controller_root()
        assert root == Path("/custom/path")
    finally:
        del os.environ["HERMES_CONTROLLER_ROOT"]


# ---- Init / status / counts ----

def test_init_db(tmp_db: Path) -> None:
    result = db.init_db(tmp_db)
    assert os.path.exists(result["db_path"])
    assert result["schema_version"] == db.SCHEMA_VERSION


def test_counts(conn: Path) -> None:
    counts = db.counts()
    assert counts["jobs"] == 0
    assert counts["tasks"] == 0
    assert counts["agent_profiles"] >= len(db.DEFAULT_AGENT_PROFILES)


def test_status_reads_db_metadata(conn: Path) -> None:
    status = db.status()
    assert "counts" in status
    assert status["execution_enabled"] is False


# ---- Jobs and tasks ----

def test_create_job(conn: Path) -> None:
    job = db.create_job("My Job", "A description", priority=2)
    assert job["id"].startswith("job_")
    assert job["title"] == "My Job"
    assert job["status"] == "queued"


def test_add_task(conn: Path) -> None:
    job = db.create_job("Job")
    task = db.add_task(job["id"], "Task 1", agent="Athena", description="First task")
    assert task["id"].startswith("task_")
    assert task["title"] == "Task 1"
    assert task["agent_name"] == "Athena"


def test_add_task_unknown_job(conn: Path) -> None:
    with pytest.raises(ValueError, match="unknown job"):
        db.add_task("nope", "Task", agent="Athena")


def test_add_task_unknown_agent(conn: Path) -> None:
    job = db.create_job("Job")
    with pytest.raises(ValueError, match="unknown agent profile"):
        db.add_task(job["id"], "Task", agent="Nonexistent")


# ---- Dependencies ----

def test_dependencies_block_readiness(conn: Path) -> None:
    job = db.create_job("Job")
    t1 = db.add_task(job["id"], "First", agent="Athena")
    t2 = db.add_task(job["id"], "Second", agent="Athena", depends_on=[t1["id"]])
    assert t1["status"] == "ready"
    assert t2["status"] == "queued"


# ---- next_task and complete_task ----

def test_next_task_assigns(conn: Path) -> None:
    job = db.create_job("Job")
    db.add_task(job["id"], "Task", agent="Athena")

    task = db.next_task("Athena")
    assert task is not None
    assert task["status"] == "assigned"


def test_next_task_returns_none_when_empty(conn: Path) -> None:
    assert db.next_task("Athena") is None


def test_complete_task_with_summary(conn: Path) -> None:
    job = db.create_job("Job")
    task = db.add_task(job["id"], "Task", agent="Athena")
    db.next_task("Athena")

    result = db.complete_task(task["id"], "done", [])
    assert result["task"]["status"] == "completed"
    assert result["task"]["summary"] == "done"


def test_complete_task_unknown_task(conn: Path) -> None:
    with pytest.raises(ValueError, match="unknown task"):
        db.complete_task("nope", "summary")


# ---- Step 2: Dispatcher (assemble_delegation_prompt) ----

def test_assemble_delegation_prompt_basic(conn: Path) -> None:
    """Should build a prompt from the task's bundle, template, and envelope."""
    job = db.create_job("Job")
    task = db.add_task(job["id"], "Research", agent="Athena")

    with db.connect() as c:
        prompt = db.assemble_delegation_prompt(c, task["id"])
    assert "Research" in prompt
    assert "Athena" in prompt


def test_assemble_delegation_prompt_unknown_task(conn: Path) -> None:
    with db.connect() as c:
        with pytest.raises(ValueError, match="task not found"):
            db.assemble_delegation_prompt(c, "nope_id")


# ---- Step 3: dispatch_next_for_agent ----

def test_dispatch_next_for_agent_no_tasks(conn: Path) -> None:
    """Should return None when no ready tasks exist."""
    result = db.dispatch_next_for_agent("Athena")
    assert result is None


def test_dispatch_next_for_agent_assigns_task(conn: Path) -> None:
    """Should mark the task as assigned and return it."""
    job = db.create_job("Job")
    db.add_task(job["id"], "Task", agent="Athena", priority=5)
    result = db.dispatch_next_for_agent("Athena")
    assert result is not None
    assert result["task"]["status"] == "assigned"


# ---- Step 4: Approval gate ----

def test_create_approval_request(conn: Path) -> None:
    """Should create an approval request and pause the task."""
    job = db.create_job("Job")
    task = db.add_task(job["id"], "Task", agent="Athena")
    approval = db.create_approval_request(
        task["id"],
        job["id"],
        action_descriptor="Run shell command",
        scope_dict={"command": "echo hello"},
        risk_level="planning",
    )
    assert approval["status"] == "pending"

    with db.connect() as c:
        t = db.connect().execute(
            "SELECT status FROM tasks WHERE id=?", (task["id"],)
        ).fetchone()
        assert t[0] == "waiting_for_approval"


def test_create_approval_request_unknown_task(conn: Path) -> None:
    with pytest.raises(ValueError, match="unknown task"):
        db.create_approval_request("nope", "nope_id", "action", {})


def test_resolve_approval_approve(conn: Path) -> None:
    """Approving should set the task back to 'assigned'."""
    job = db.create_job("Job")
    task = db.add_task(job["id"], "Task", agent="Athena")
    approval = db.create_approval_request(
        task["id"], job["id"], "action", {}, risk_level="planning",
    )
    resolved = db.resolve_approval(
        approval["id"], approved=True, approver="admin",
    )
    assert resolved["status"] == "approved"

    with db.connect() as c:
        t = db.connect().execute(
            "SELECT status FROM tasks WHERE id=?", (task["id"],)
        ).fetchone()
        assert t[0] == "assigned"


def test_resolve_approval_deny(conn: Path) -> None:
    """Denying should block the task."""
    job = db.create_job("Job")
    task = db.add_task(job["id"], "Task", agent="Athena")
    approval = db.create_approval_request(
        task["id"], job["id"], "action", {}, risk_level="planning",
    )
    resolved = db.resolve_approval(approval["id"], approved=False, approver="admin")
    assert resolved["status"] == "denied"

    with db.connect() as c:
        t = db.connect().execute(
            "SELECT status FROM tasks WHERE id=?", (task["id"],)
        ).fetchone()
        assert t[0] == "blocked"


def test_resolve_approval_not_pending(conn: Path) -> None:
    with pytest.raises(ValueError, match="unknown approval request"):
        db.resolve_approval("no_approval", approved=True, approver="admin")


def test_list_pending_approvals_empty(conn: Path) -> None:
    pending = db.list_pending_approvals()
    assert pending == []


def test_list_pending_approvals(conn: Path) -> None:
    job = db.create_job("Job")
    task = db.add_task(job["id"], "Task", agent="Athena")
    db.create_approval_request(task["id"], job["id"], "action", {})

    pending = db.list_pending_approvals()
    assert len(pending) == 1
    assert pending[0]["status"] == "pending"


# ---- Step 5: Synthesis ----

def test_synthesize_job(conn: Path) -> None:
    """Should succeed when all tasks are completed."""
    job = db.create_job("Job")
    t1 = db.add_task(job["id"], "Task 1", agent="Athena")
    t2 = db.add_task(job["id"], "Task 2", agent="Hephaestus")

    db.next_task("Athena")
    db.complete_task(t1["id"], "T1 done")
    db.next_task("Hephaestus")
    db.complete_task(t2["id"], "T2 done")

    result = db.synthesize_job(job["id"])
    assert result["job_id"] == job["id"]
    assert result["task_summaries_count"] == 2
    assert "SYNTHESIS" in result["synthesis_text"]
    assert "Task 1" in result["synthesis_text"]
    assert "Task 2" in result["synthesis_text"]


def test_synthesize_job_non_terminal_fails(conn: Path) -> None:
    """Should raise ValueError when tasks are still active."""
    job = db.create_job("Job")
    db.add_task(job["id"], "Task", agent="Athena")
    with pytest.raises(ValueError, match="not all tasks are terminal"):
        db.synthesize_job(job["id"])


def test_synthesize_job_unknown_job(conn: Path) -> None:
    with pytest.raises(ValueError, match="unknown job"):
        db.synthesize_job("nope_id")


def test_synthesize_job_empty_job_fails(conn: Path) -> None:
    """Job with no tasks should raise ValueError."""
    job = db.create_job("Empty Job")
    with pytest.raises(ValueError, match="job has no tasks"):
        db.synthesize_job(job["id"])


# ---- Step 6: Execution toggle helpers ----

def test_set_execution_enabled(conn: Path) -> None:
    result = db.set_execution_enabled(True)
    assert result["execution_enabled"] is True
    assert db.get_execution_enabled() is True

    result = db.get_execution_enabled()
    assert result is True

    db.set_execution_enabled(False)
    assert db.get_execution_enabled() is False


def test_get_execution_enabled_defaults_false(conn: Path) -> None:
    assert db.get_execution_enabled() is False


# ---- Step 7: status() reads from DB ----

def test_status_reflects_execution_flag(conn: Path) -> None:
    assert db.get_execution_enabled() is False
    db.set_execution_enabled(True)
    status = db.status()
    assert status["execution_enabled"] is True


# ---- Board projection ----

def test_board_projection(conn: Path) -> None:
    proj = db.board_projection()
    assert "jobs" in proj
    assert "tasks" in proj
    assert "queues" in proj


# ---- Secret scanning ----

def test_secret_scanning_blocks_api_key(conn: Path) -> None:
    with pytest.raises(ValueError, match="secret"):
        db.create_job("My Job", description="api_key=sk-1234567890abcdef")


# ---- CLI commands test ----

def test_controller_cli_dispatch_parser():
    from hermes_cli.controller import build_parser, controller_command
    import argparse

    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers()
    ctrl_parser = build_parser(sub)

    args = ctrl_parser.parse_args(["dispatch", "--agent", "Athena"])
    assert args.controller_action == "dispatch"
    assert args.agent == "Athena"


def test_controller_cli_set_execution_parser():
    from hermes_cli.controller import build_parser
    import argparse

    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers()
    ctrl_parser = build_parser(sub)

    args = ctrl_parser.parse_args(["set-execution", "true"])
    assert args.controller_action == "set-execution"
    assert args.enabled == "true"


def test_controller_cli_approve_parser():
    from hermes_cli.controller import build_parser
    import argparse

    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers()
    ctrl_parser = build_parser(sub)

    args = ctrl_parser.parse_args(["approve", "appr_123", "--approve"])
    assert args.controller_action == "approve"
    assert args.approval_id == "appr_123"
    assert args.approve is True
