#!/usr/bin/env python3
"""MCP stdio server for Hermes Controller task tools.

Register in a profile's config.yaml:

  mcp_servers:
    controller-tools:
      command: python3
      args:
        - /path/to/controller_mcp_server.py
        - --agent-name
        - Athena

The server exposes controller tools filtered by the agent's role.
"""

from __future__ import annotations

import json
import sys
import os
import sqlite3
from pathlib import Path
from typing import Any
from uuid import uuid4
from datetime import datetime, timezone


# ---------------------------------------------------------------------------
# Shared DB plumbing (identical to task_tools.py / controller_db.py)
# ---------------------------------------------------------------------------

def _get_db_path() -> Path:
    override = os.environ.get("HERMES_CONTROLLER_DB", "").strip()
    if override:
        return Path(override).expanduser()
    root = os.environ.get("HERMES_CONTROLLER_ROOT", "").strip()
    if root:
        return Path(root).expanduser() / "controller" / "controller.db"
    return Path.home() / ".hermes" / "controller" / "controller.db"


def _conn() -> sqlite3.Connection:
    c = sqlite3.connect(str(_get_db_path()))
    c.row_factory = sqlite3.Row
    return c


def _row_to_dict(row) -> dict:
    if row is None:
        return {}
    return dict(row)


def _now_ts() -> int:
    import time
    return int(time.time())


# ---------------------------------------------------------------------------
# Controller task functions (same as task_tools.py)
# ---------------------------------------------------------------------------

def create_task(job_id: str, title: str, agent: str,
                description: str = None, priority: int = 0,
                depends_on: list = None, agent_name: str = None) -> dict:
    from hermes_cli import controller_db as db
    if agent_name is None:
        agent_name = agent
    return db.add_task(
        job_id, title, agent=agent_name, description=description,
        priority=priority, depends_on=depends_on or [],
    )


def list_tasks(agent: str = None, status: str = None) -> list:
    c = _conn()
    try:
        q = "SELECT * FROM tasks WHERE 1=1"
        params = []
        if agent:
            q += " AND LOWER(agent_name) LIKE LOWER(?)"
            params.append(f"%{agent}%")
        if status:
            q += " AND status = ?"
            params.append(status)
        q += " ORDER BY created_at DESC"
        return [dict(r) for r in c.execute(q, params).fetchall()]
    finally:
        c.close()


def get_task(task_id: str) -> dict:
    c = _conn()
    try:
        row = c.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone()
        return dict(row) if row else {}
    finally:
        c.close()


def requeue_task(task_id: str, reason: str = "") -> dict:
    c = _conn()
    try:
        ts = _now_ts()
        c.execute(
            "UPDATE tasks SET status='ready', summary=NULL, updated_at=? WHERE id=?",
            (ts, task_id),
        )
        c.execute(
            "INSERT INTO task_events(task_id,event_type,actor,details_json,created_at) VALUES(?,?,?,?,?)",
            (task_id, "task_requeued", "controller",
             json.dumps({"reason": reason}, sort_keys=True), ts),
        )
        c.commit()
        return dict(c.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone())
    finally:
        c.close()


def list_pending_approvals() -> list:
    c = _conn()
    try:
        return [dict(r) for r in c.execute(
            "SELECT * FROM approvals WHERE status='pending' ORDER BY created_at DESC"
        ).fetchall()]
    finally:
        c.close()


def resolve_approval(approval_id: str, approve: bool = True,
                     approver: str = "operator", note: str = "") -> dict:
    c = _conn()
    try:
        ts = _now_ts()
        status = "approved" if approve else "denied"
        c.execute(
            "UPDATE approvals SET status=?, approver=?, note=?, updated_at=? WHERE id=?",
            (status, approver, note, ts, approval_id),
        )
        if approve:
            c.execute(
                "UPDATE tasks SET status='ready', updated_at=? WHERE id IN "
                "(SELECT task_id FROM approvals WHERE id=?)",
                (ts, approval_id),
            )
        else:
            c.execute(
                "UPDATE tasks SET status='cancelled', updated_at=? WHERE id IN "
                "(SELECT task_id FROM approvals WHERE id=?)",
                (ts, approval_id),
            )
        c.execute(
            "INSERT INTO task_events(task_id,event_type,actor,details_json,created_at) VALUES(?,?,?,?,?)",
            (None, "approval_resolved", approver,
             json.dumps({"approval_id": approval_id, "status": status}, sort_keys=True), ts),
        )
        c.commit()
        return dict(c.execute("SELECT * FROM approvals WHERE id=?", (approval_id,)).fetchone())
    finally:
        c.close()


def controller_status() -> dict:
    c = _conn()
    try:
        counts = {}
        for table in ["jobs", "tasks", "task_events", "approvals", "artifacts",
                       "prompt_bundles", "delegation_templates", "context_envelopes",
                       "output_schemas", "task_dependencies", "controller_metadata"]:
            r = c.execute(f"SELECT COUNT(*) FROM {table}").fetchone()
            counts[table] = r[0] if r else 0
        meta = dict(c.execute("SELECT * FROM controller_metadata LIMIT 1").fetchone())
        counts["db_path"] = str(_get_db_path())
        return counts
    finally:
        c.close()


def set_execution_enabled(enabled: bool) -> dict:
    c = _conn()
    try:
        ts = _now_ts()
        val = "true" if enabled else "false"
        c.execute(
            "INSERT OR REPLACE INTO controller_metadata(key,value,updated_at) VALUES('execution_enabled',?,?)",
            (val, ts),
        )
        c.commit()
        return {"execution_enabled": enabled}
    finally:
        c.close()


def my_task(agent_name: str) -> dict:
    """Get current assignment for this agent."""
    c = _conn()
    try:
        for status in ("running", "ready", "assigned"):
            row = c.execute(
                "SELECT * FROM tasks WHERE agent_name=? AND status=? "
                "ORDER BY started_at DESC LIMIT 1",
                (agent_name, status),
            ).fetchone()
            if row:
                task = dict(row)
                # Attach the delegation prompt
                try:
                    from hermes_cli.dispatcher import assemble_delegation_prompt
                    c2 = _conn()
                    task["delegation_prompt"] = assemble_delegation_prompt(c2, task["id"])
                    c2.close()
                except Exception:
                    task["delegation_prompt"] = ""
                return task
        return {}
    finally:
        c.close()


def report_completion(task_id: str, summary: str,
                      artifacts: list = None, artifact: list = None) -> dict:
    if artifact is not None:
        artifacts = artifact
    c = _conn()
    try:
        ts = _now_ts()
        c.execute(
            "UPDATE tasks SET status='completed', summary=?, completed_at=?, updated_at=? WHERE id=?",
            (summary[:2000], ts, ts, task_id),
        )
        c.execute(
            "INSERT INTO task_events(task_id,event_type,actor,details_json,created_at) VALUES(?,?,?,?,?)",
            (task_id, "task_completed", "agent",
             json.dumps({"summary_length": len(summary)}, sort_keys=True), ts),
        )
        if artifacts:
            for a in artifacts:
                c.execute(
                    "INSERT INTO artifacts(task_id,path,created_at) VALUES(?,?,?)",
                    (task_id, a, ts),
                )
        c.commit()
        return get_task(task_id)
    finally:
        c.close()


def report_failure(task_id: str, error: str) -> dict:
    c = _conn()
    try:
        ts = _now_ts()
        c.execute(
            "UPDATE tasks SET status='failed', summary=?, updated_at=? WHERE id=?",
            (error[:500], ts, task_id),
        )
        c.execute(
            "INSERT INTO task_events(task_id,event_type,actor,details_json,created_at) VALUES(?,?,?,?,?)",
            (task_id, "task_failed", "agent",
             json.dumps({"error": error[:500]}, sort_keys=True), ts),
        )
        c.commit()
        return dict(c.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone())
    finally:
        c.close()


def request_approval(task_id: str, scope: str = "", impact: str = "",
                     justification: str = "") -> dict:
    c = _conn()
    try:
        ts = _now_ts()
        c.execute(
            "UPDATE tasks SET status='waiting_for_approval', updated_at=? WHERE id=?",
            (ts, task_id),
        )
        approval_id = f"approval_{uuid4().hex[:16]}"
        c.execute(
            "INSERT INTO approvals(id,task_id,status,scope_json,impact_justification,created_at,updated_at) VALUES(?,?,?,?,?,?,?)",
            (approval_id, task_id, "pending",
             json.dumps({"scope": scope, "impact": impact}, sort_keys=True),
             justification, ts, ts),
        )
        c.execute(
            "INSERT INTO task_events(task_id,event_type,actor,details_json,created_at) VALUES(?,?,?,?,?)",
            (task_id, "approval_requested", "agent",
             json.dumps({"approval_id": approval_id}, sort_keys=True), ts),
        )
        c.commit()
        return dict(c.execute("SELECT * FROM approvals WHERE id=?", (approval_id,)).fetchone())
    finally:
        c.close()


def log_progress(task_id: str, progress: str) -> dict:
    c = _conn()
    try:
        ts = _now_ts()
        c.execute("UPDATE tasks SET updated_at=? WHERE id=?", (ts, task_id))
        c.execute(
            "INSERT INTO task_events(task_id,event_type,actor,details_json,created_at) VALUES(?,?,?,?,?)",
            (task_id, "agent_progress", "agent",
             json.dumps({"progress": progress}, sort_keys=True), ts),
        )
        c.commit()
        return {"task_id": task_id, "progress": progress, "timestamp": ts}
    finally:
        c.close()


# ---------------------------------------------------------------------------
# Tool definitions (MCP tool schema)
# ---------------------------------------------------------------------------

ALL_TOOLS = {
    "controller_create_task": {
        "name": "controller_create_task",
        "description": "Create a new task in the Hermes Controller. Requires job_id, title, and target agent.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "job_id": {"type": "string", "description": "Parent job ID"},
                "title": {"type": "string", "description": "Task title"},
                "agent": {"type": "string", "description": "Target agent profile name"},
                "description": {"type": "string", "description": "Optional task description"},
                "priority": {"type": "integer", "description": "Priority (higher first)", "default": 0},
                "depends_on": {"type": "array", "items": {"type": "string"}, "description": "Task IDs this depends on"},
            },
            "required": ["job_id", "title", "agent"],
        },
    },
    "controller_list_tasks": {
        "name": "controller_list_tasks",
        "description": "List controller tasks, optionally filtered by agent name and/or status.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "agent": {"type": "string", "description": "Filter by agent (partial match)"},
                "status": {"type": "string", "description": "Filter by exact status"},
            },
            "required": [],
        },
    },
    "controller_get_task": {
        "name": "controller_get_task",
        "description": "Get a single task by its ID.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "task_id": {"type": "string", "description": "Task ID"},
            },
            "required": ["task_id"],
        },
    },
    "controller_requeue_task": {
        "name": "controller_requeue_task",
        "description": "Re-queue a failed or completed task back to ready status.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "task_id": {"type": "string", "description": "Task ID to re-queue"},
                "reason": {"type": "string", "description": "Why it's being re-queued"},
            },
            "required": ["task_id"],
        },
    },
    "controller_list_pending_approvals": {
        "name": "controller_list_pending_approvals",
        "description": "List all pending approval requests.",
        "inputSchema": {
            "type": "object",
            "properties": {},
            "required": [],
        },
    },
    "controller_resolve_approval": {
        "name": "controller_resolve_approval",
        "description": "Approve or deny a pending approval request.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "approval_id": {"type": "string", "description": "Approval ID"},
                "approve": {"type": "boolean", "description": "True to approve, false to deny"},
                "approver": {"type": "string", "description": "Who is approving", "default": "operator"},
                "note": {"type": "string", "description": "Optional note"},
            },
            "required": ["approval_id", "approve"],
        },
    },
    "controller_status": {
        "name": "controller_status",
        "description": "Get Hermes Controller status and DB metadata.",
        "inputSchema": {
            "type": "object",
            "properties": {},
            "required": [],
        },
    },
    "controller_set_execution_enabled": {
        "name": "controller_set_execution_enabled",
        "description": "Toggle controller execution mode on/off.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "enabled": {"type": "boolean", "description": "True to enable execution mode"},
            },
            "required": ["enabled"],
        },
    },
    "controller_my_task": {
        "name": "controller_my_task",
        "description": "Get the currently assigned or ready task for this agent. Returns full task details including the delegation prompt to follow.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "agent_name": {"type": "string", "description": "This agent's profile name (auto-injected by config)"},
            },
            "required": [],
        },
    },
    "controller_report_completion": {
        "name": "controller_report_completion",
        "description": "Mark your assigned task as completed with a summary and optional artifact paths.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "task_id": {"type": "string", "description": "Task ID being completed"},
                "summary": {"type": "string", "description": "Brief summary of what was accomplished"},
                "artifacts": {"type": "array", "items": {"type": "string"}, "description": "File paths or references produced"},
                "artifact": {"type": "array", "items": {"type": "string"}, "description": "Alias for artifacts"},
            },
            "required": ["task_id", "summary"],
        },
    },
    "controller_report_failure": {
        "name": "controller_report_failure",
        "description": "Mark your assigned task as failed with an error description.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "task_id": {"type": "string", "description": "Task ID that failed"},
                "error": {"type": "string", "description": "Description of what went wrong"},
            },
            "required": ["task_id", "error"],
        },
    },
    "controller_request_approval": {
        "name": "controller_request_approval",
        "description": "Request operator approval for a task that requires human review before proceeding.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "task_id": {"type": "string", "description": "Task requiring approval"},
                "scope": {"type": "string", "description": "What the approval covers"},
                "impact": {"type": "string", "description": "Potential impact if approved"},
                "justification": {"type": "string", "description": "Why approval is needed"},
            },
            "required": ["task_id"],
        },
    },
    "controller_log_progress": {
        "name": "controller_log_progress",
        "description": "Log an intermediate progress update for a running task. Use for milestones during long-running work.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "task_id": {"type": "string", "description": "Task being updated"},
                "progress": {"type": "string", "description": "Progress note"},
            },
            "required": ["task_id", "progress"],
        },
    },
}

# Tool sets by role
HERMIONE_TOOLS = [
    "controller_create_task", "controller_list_tasks", "controller_get_task",
    "controller_requeue_task", "controller_list_pending_approvals",
    "controller_resolve_approval", "controller_status",
    "controller_set_execution_enabled", "controller_log_progress",
]

SPECIALIST_TOOLS = [
    "controller_my_task", "controller_report_completion",
    "controller_report_failure", "controller_request_approval",
    "controller_log_progress",
]

AEGIS_EXTRA_TOOLS = ["controller_get_task"]

# Handler dispatch
HANDLERS = {
    "controller_create_task": create_task,
    "controller_list_tasks": list_tasks,
    "controller_get_task": get_task,
    "controller_requeue_task": requeue_task,
    "controller_list_pending_approvals": list_pending_approvals,
    "controller_resolve_approval": resolve_approval,
    "controller_status": controller_status,
    "controller_set_execution_enabled": set_execution_enabled,
    "controller_my_task": my_task,
    "controller_report_completion": report_completion,
    "controller_report_failure": report_failure,
    "controller_request_approval": request_approval,
    "controller_log_progress": log_progress,
}


# ---------------------------------------------------------------------------
# MCP Protocol
# ---------------------------------------------------------------------------

def run_server(agent_name: str = "Hermione", include_tools: list[str] = None):
    """Run MCP stdio server loop.
    
    Reads JSON-RPC from stdin, writes responses to stdout.
    https://modelcontextprotocol.io/docs/concepts/transports#stdio
    """
    if include_tools:
        tools = {n: ALL_TOOLS[n] for n in include_tools if n in ALL_TOOLS}
    else:
        tools = ALL_TOOLS

    # Initialize sys.stdin/stdout to text mode for JSON
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")

    # Ensure sys.path includes the controller package
    ctrl_dir = Path(__file__).resolve().parent
    if str(ctrl_dir) not in sys.path:
        sys.path.insert(0, str(ctrl_dir))

    while True:
        try:
            line = sys.stdin.readline()
            if not line:
                break
            
            msg = json.loads(line)
            method = msg.get("method", "")
            msg_id = msg.get("id")
            params = msg.get("params", {})

            if method == "initialize":
                result = {
                    "protocolVersion": "2026-01-29",  # MCP v2
                    "capabilities": {
                        "tools": {"listChanged": False},
                    },
                    "serverInfo": {
                        "name": "hermes-controller-tools",
                        "version": "0.1.0",
                    },
                }
                write_response(msg_id, result, error=None)

            elif method == "tools/list":
                result = {
                    "tools": list(tools.values()),
                }
                write_response(msg_id, result, error=None)

            elif method == "tools/call":
                tool_name = params.get("name", "")
                arguments = params.get("arguments", {})
                if tool_name not in tools:
                    write_response(
                        msg_id, None,
                        error={"code": -32601, "message": f"Tool not found: {tool_name}"},
                    )
                    continue
                try:
                    handler = HANDLERS[tool_name]
                    # Inject agent_name for tools that need it
                    if tool_name == "controller_my_task":
                        arguments.setdefault("agent_name", agent_name)
                    if tool_name == "controller_create_task":
                        arguments.setdefault("agent_name", arguments.get("agent"))
                    result = handler(**arguments)
                    content = [{
                        "type": "text",
                        "text": json.dumps(result, indent=2, sort_keys=True, default=str),
                    }]
                    write_response(msg_id, {"content": content, "isError": False}, error=None)
                except Exception as e:
                    write_response(
                        msg_id,
                        {"content": [{"type": "text", "text": f"Error: {e}"}], "isError": True},
                        error={"code": -32603, "message": str(e)},
                    )

            elif method == "notifications/initialized":
                # No-op; server ready
                pass

            else:
                if msg_id is not None:
                    write_response(
                        msg_id, None,
                        error={"code": -32601, "message": f"Method not found: {method}"},
                    )

        except json.JSONDecodeError:
            continue
        except KeyboardInterrupt:
            break
        except Exception as e:
            if msg_id is not None:
                write_response(
                    msg_id, None,
                    error={"code": -32603, "message": f"Internal error: {e}"},
                )


def write_response(msg_id: Any, result: Any = None, error: dict | None = None):
    """Write a JSON-RPC 2.0 response to stdout."""
    resp = {"jsonrpc": "2.0", "id": msg_id}
    if error:
        resp["error"] = error
    else:
        resp["result"] = result
    sys.stdout.write(json.dumps(resp, default=str) + "\n")
    sys.stdout.flush()


def main():
    import argparse
    parser = argparse.ArgumentParser(description="Hermes Controller MCP stdio server")
    parser.add_argument("--agent-name", default="Hermione", help="Agent profile name")
    parser.add_argument("--tools", nargs="*", help="Specific tools to expose (default: based on role)")
    args = parser.parse_args()

    if args.tools:
        include_tools = args.tools
    elif args.agent_name == "Hermione":
        include_tools = HERMIONE_TOOLS
    else:
        include_tools = SPECIALIST_TOOLS[:]
        if args.agent_name == "Aegis":
            include_tools.extend(AEGIS_EXTRA_TOOLS)

    run_server(agent_name=args.agent_name, include_tools=include_tools)


if __name__ == "__main__":
    main()
