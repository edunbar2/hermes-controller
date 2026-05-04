from __future__ import annotations

import json
import sqlite3

import pytest

from hermes_cli import controller_db as db
from hermes_cli.controller import build_parser, controller_command


@pytest.fixture()
def controller_db(tmp_path, monkeypatch):
    path = tmp_path / "controller.db"
    monkeypatch.setenv("HERMES_CONTROLLER_DB", str(path))
    yield path


def test_init_uses_wal_and_creates_tables(controller_db):
    result = db.init_db()
    assert result["journal_mode"] == "wal"
    assert controller_db.exists()

    with sqlite3.connect(controller_db) as conn:
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        for name in {
            "jobs",
            "tasks",
            "task_events",
            "artifacts",
            "approval_requests",
            "agent_profiles",
            "prompt_bundles",
            "delegation_templates",
            "context_envelopes",
            "output_schemas",
            "task_dependencies",
        }:
            assert name in tables
        assert conn.execute("PRAGMA journal_mode").fetchone()[0] == "wal"


def test_create_job_add_tasks_dependency_events_and_artifact_refs(controller_db):
    db.init_db()
    job = db.create_job("Plan dashboard enhancement", "Planning only", priority=3)
    first = db.add_task(
        job["id"],
        "Research options",
        agent="Athena",
        priority=5,
        obsidian_artifacts=["/opt/obsidian_vault/Agent-Shared/reports/input.md"],
    )
    child = db.add_task(job["id"], "Review risk", agent="Aegis", depends_on=[first["id"]])

    assert first["status"] == "ready"
    assert child["status"] == "queued"

    with db.connect(controller_db) as conn:
        event_types = [r[0] for r in conn.execute("SELECT event_type FROM task_events ORDER BY id")]
        assert "job_created" in event_types
        assert event_types.count("task_created") == 2
        artifact = conn.execute("SELECT path, kind, trust_level FROM artifacts").fetchone()
        assert tuple(artifact) == (
            "/opt/obsidian_vault/Agent-Shared/reports/input.md",
            "obsidian_ref",
            "untrusted",
        )

    assigned = db.next_task("Athena")
    assert assigned["id"] == first["id"]
    assert assigned["status"] == "assigned"

    result = db.complete_task(first["id"], "Research complete", artifacts=["/opt/obsidian_vault/Agent-Shared/reports/result.md"])
    assert child["id"] in result["unblocked_task_ids"]
    assert result["task"]["status"] == "completed"

    next_aegis = db.next_task("Aegis")
    assert next_aegis["id"] == child["id"]


def test_per_agent_queue_priority_fifo_and_completion_exposes_next(controller_db):
    db.init_db()
    job = db.create_job("Athena backlog")
    low = db.add_task(job["id"], "Low priority", agent="Athena", priority=0)
    high = db.add_task(job["id"], "High priority", agent="Athena", priority=10)
    fifo = db.add_task(job["id"], "FIFO same priority", agent="Athena", priority=0)

    assert db.next_task("Athena")["id"] == high["id"]
    # Repeated dispatch polls should not hand Athena overlapping assignments.
    assert db.next_task("Athena")["id"] == high["id"]
    completed = db.complete_task(high["id"], "done")
    assert completed["next_task_available_for_agent"]["id"] == low["id"]
    assert db.next_task("Athena")["id"] == low["id"]
    assert db.next_task("Athena")["id"] == low["id"]
    db.complete_task(low["id"], "done")
    assert db.next_task("Athena")["id"] == fifo["id"]


def test_status_and_board_polling_defaults_and_execution_disabled(controller_db):
    db.init_db()
    status = db.status()
    board = db.board_projection()
    assert status["polling_defaults"] == {"default_seconds": 10, "active_seconds": 5}
    assert board["polling_defaults"] == {"default_seconds": 10, "active_seconds": 5}
    assert status["execution_enabled"] is False
    assert board["execution_enabled"] is False
    assert status["planning_only"] is True


def test_secret_like_content_rejected(controller_db):
    db.init_db()
    with pytest.raises(ValueError, match="secret-like"):
        db.create_job("bad", "api_key=super-secret-value")
    with pytest.raises(ValueError, match="secret-like"):
        db.create_job("bad", "github_pat_abcdefghijklmnopqrstuvwxyz123456")
    with pytest.raises(ValueError, match="secret-like"):
        db.create_job("bad", "AKIAABCDEFGHIJKLMNOP")
    job = db.create_job("ok")
    with pytest.raises(ValueError, match="secret-like"):
        db.add_task(job["id"], "bad", agent="Athena", description="password: hunter2")
    task = db.add_task(job["id"], "ok", agent="Athena")
    with pytest.raises(ValueError, match="secret-like"):
        db.complete_task(task["id"], "token=abc123")


def test_artifact_refs_must_stay_under_obsidian_vault(controller_db):
    db.init_db()
    job = db.create_job("artifact boundaries")
    with pytest.raises(ValueError, match="Obsidian vault"):
        db.add_task(job["id"], "bad artifact", agent="Athena", obsidian_artifacts=["/tmp/outside.md"])
    task = db.add_task(job["id"], "ok artifact", agent="Athena", obsidian_artifacts=["/opt/obsidian_vault/Agent-Shared/in.md"])
    with pytest.raises(ValueError, match="Obsidian vault"):
        db.complete_task(task["id"], "done", artifacts=["/tmp/result.md"])


def test_cli_parser_smoke_json(controller_db, capsys):
    parser = __import__("argparse").ArgumentParser()
    sub = parser.add_subparsers(dest="command")
    controller = build_parser(sub)
    controller.set_defaults(func=controller_command)

    args = parser.parse_args(["controller", "init", "--json"])
    assert args.func(args) == 0
    init_payload = json.loads(capsys.readouterr().out)
    assert init_payload["journal_mode"] == "wal"

    args = parser.parse_args(["controller", "status", "--json"])
    assert args.func(args) == 0
    status_payload = json.loads(capsys.readouterr().out)
    assert status_payload["execution_enabled"] is False
    assert status_payload["polling_defaults"] == {"default_seconds": 10, "active_seconds": 5}
