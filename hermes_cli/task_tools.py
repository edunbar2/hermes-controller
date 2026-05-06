"""Controller task tools for MCP / agent profile consumption.

Hermes Controller exposes task management as callable tools so that agent
profiles can interact with the controller during their own execution.  These
tools are defined here as MCP-compatible declarations and can be:
- Registered via the native MCP client in a profile's config.yaml
- Or invoked directly via subprocess as: hermes controller task <tool> ...

Each tool works against the shared DB at ~/.hermes/controller/controller.db,
so any profile that has these tools loaded reads/writes the same control plane.
"""

from __future__ import annotations

import json
import sys
import os
import sqlite3
from pathlib import Path

# ---------------------------------------------------------------------------
# Shared DB plumbing (copied from controller_db to avoid circular imports)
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


# ---------------------------------------------------------------------------
# Tools callable by HERMIONE (orchestrator)
# ---------------------------------------------------------------------------

def create_task(job_id: str, title: str, agent: str,
                description: str = None, priority: int = 0,
                depends_on: list = None) -> dict:
    """Create a new task in the controller DB.
    
    Args:
        job_id: Parent job ID.
        title: Task title.
        agent: Target agent profile name.
        description: Optional task description.
        priority: Priority (default 0).
        depends_on: List of task IDs this depends on.
    
    Returns:
        Dict with task details including id.
    """
    from hermes_cli import controller_db as db
    return db.add_task(
        job_id, title, agent=agent, description=description,
        priority=priority, depends_on=depends_on or [],
    )


def list_tasks(agent: str = None, status: str = None) -> list[dict]:
    """List tasks, optionally filtered by agent and/or status.
    
    Args:
        agent: Filter by agent name (case-insensitive partial match).
        status: Filter by exact status.
    
    Returns:
        List of task dicts.
    """
    c = _conn()
    try:
        q = "SELECT * FROM tasks WHERE 1=1"
        params: list = []
        if agent:
            q += " AND LOWER(agent_name) LIKE LOWER(?)"
            params.append(f"%{agent}%")
        if status:
            q += " AND status = ?"
            params.append(status)
        q += " ORDER BY created_at DESC"
        return [_row_to_dict(r) for r in c.execute(q, params).fetchall()]
    finally:
        c.close()


def get_task(task_id: str) -> dict:
    """Get a single task by ID.
    
    Args:
        task_id: The task ID.
    
    Returns:
        Task dict or empty dict if not found.
    """
    c = _conn()
    try:
        return _row_to_dict(c.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone())
    finally:
        c.close()


def requeue_task(task_id: str, *, reason: str = "") -> dict:
    """Re-queue a failed or completed task back to ready.
    
    Args:
        task_id: The task ID.
        reason: Why it's being re-queued.
    
    Returns:
        Updated task dict.
    """
    from hermes_cli.controller_db import now_ts
    c = _conn()
    try:
        ts = now_ts()
        c.execute(
            "UPDATE tasks SET status='ready', summary=NULL, updated_at=? WHERE id=?",
            (ts, task_id),
        )
        from hermes_cli.dispatcher import _event
        _event(c, "task_requeued", task_id=task_id, details={"reason": reason})
        c.commit()
        return _row_to_dict(c.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone())
    finally:
        c.close()


def list_pending_approvals() -> list[dict]:
    """List all pending approval requests.
    
    Returns:
        List of approval dicts.
    """
    from hermes_cli.controller_db import list_pending_approvals as _lp
    return _lp()


def resolve_approval(approval_id: str, approved: bool,
                     approver: str = "operator", note: str = "") -> dict:
    """Approve or deny a pending approval request.
    
    Args:
        approval_id: The approval ID.
        approved: True to approve, False to deny.
        approver: Who is approving.
        note: Optional note.
    
    Returns:
        Updated approval dict.
    """
    from hermes_cli.controller_db import resolve_approval as _ra
    return _ra(approval_id, approved=approved, approver=approver, note=note)


def set_execution_enabled(enabled: bool) -> dict:
    """Toggle controller execution enabled state.
    
    Args:
        enabled: True to enable execution mode.
    
    Returns:
        Updated metadata dict.
    """
    from hermes_cli.controller_db import set_execution_enabled as _se
    return _se(enabled)


def controller_status() -> dict:
    """Get controller status and metadata.
    
    Returns:
        Status dict.
    """
    from hermes_cli.controller_db import status
    return status()


# ---------------------------------------------------------------------------
# Tools callable by SPECIALIST AGENTS (Athena, Hephaestus, etc.)
# ---------------------------------------------------------------------------

def my_task(agent_name: str) -> dict:
    """Get the currently assigned running task for this agent.
    
    When an agent is dispatched, its task transitions to 'running'. This tool
    lets the agent retrieve full details about its current assignment.
    
    Args:
        agent_name: The agent's profile name (e.g., 'Athena', 'Hephaestus').
    
    Returns:
        Task dict with title, description, prompt_bundle, delegation template, etc.
    """
    c = _conn()
    try:
        row = c.execute(
            "SELECT * FROM tasks WHERE agent_name=? AND status='running' ORDER BY started_at DESC LIMIT 1",
            (agent_name,),
        ).fetchone()
        task = _row_to_dict(row)
        if not task:
            # Also check for assigned/ready tasks (agent may call before dispatch completes)
            row = c.execute(
                "SELECT * FROM tasks WHERE agent_name=? AND status IN ('ready','assigned') ORDER BY priority DESC, created_at ASC LIMIT 1",
                (agent_name,),
            ).fetchone()
            task = _row_to_dict(row)
        
        if task:
            # Attach assembled delegation prompt
            try:
                from hermes_cli.dispatcher import assemble_delegation_prompt
                c2 = _conn()
                task["delegation_prompt"] = assemble_delegation_prompt(c2, task["id"])
                c2.close()
            except Exception:
                task["delegation_prompt"] = ""
        return task
    finally:
        c.close()


def report_completion(task_id: str, summary: str,
                      artifacts: list = None) -> dict:
    """Mark a task as completed with a summary and optional artifact paths.
    
    Specialist agents call this when they've finished their assigned work.
    
    Args:
        task_id: The task being completed.
        summary: Brief summary of what was accomplished.
        artifacts: List of file paths or references produced.
    
    Returns:
        Updated task dict.
    """
    from hermes_cli.controller_db import complete_task, now_ts
    from hermes_cli.dispatcher import _event
    c = _conn()
    try:
        ts = now_ts()
        artifact_list = artifacts or []
        result = complete_task(task_id, summary, artifact_list)
        _event(c, "agent_reported_completion", task_id=task_id,
               details={"summary_length": len(summary), "artifact_count": len(artifact_list)})
        c.commit()
        return result
    finally:
        c.close()


def report_failure(task_id: str, error: str) -> dict:
    """Mark a task as failed with an error description.
    
    Specialist agents call this when they cannot complete their assignment.
    
    Args:
        task_id: The task that failed.
        error: Description of what went wrong.
    
    Returns:
        Updated task dict.
    """
    from hermes_cli.controller_db import now_ts
    from hermes_cli.dispatcher import _event
    c = _conn()
    try:
        ts = now_ts()
        c.execute(
            "UPDATE tasks SET status='failed', summary=?, updated_at=? WHERE id=?",
            (error[:500], ts, task_id),
        )
        _event(c, "agent_reported_failure", task_id=task_id,
               details={"error": error[:500]})
        c.commit()
        return _row_to_dict(c.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone())
    finally:
        c.close()


def request_approval(task_id: str, scope: str = "", impact: str = "",
                     justification: str = "") -> dict:
    """Request operator approval for a task that requires it.
    
    Specialist agents call this when they need human review before proceeding.
    
    Args:
        task_id: The task requiring approval.
        scope: What the approval covers.
        impact: Potential impact if approved.
        justification: Why approval is needed.
    
    Returns:
        Created approval dict.
    """
    from hermes_cli.controller_db import now_ts, new_id
    from hermes_cli.dispatcher import _event
    c = _conn()
    try:
        # Transition task to waiting_for_approval
        ts = now_ts()
        c.execute(
            "UPDATE tasks SET status='waiting_for_approval', updated_at=? WHERE id=?",
            (ts, task_id),
        )
        
        approval_id = new_id("approval")
        c.execute(
            "INSERT INTO approvals(id,task_id,status,scope_json,impact_justification,created_at,updated_at) VALUES(?,?,?,?,?,?,?)",
            (
                approval_id, task_id, "pending",
                json.dumps({"scope": scope, "impact": impact}),
                justification, ts, ts,
            ),
        )
        _event(c, "approval_requested", task_id=task_id,
               details={"approval_id": approval_id})
        c.commit()
        return _row_to_dict(
            c.execute("SELECT * FROM approvals WHERE id=?", (approval_id,)).fetchone()
        )
    finally:
        c.close()


def log_progress(task_id: str, progress: str) -> dict:
    """Log an intermediate progress update for a running task.
    
    Specialist agents call this to record milestones during long-running work.
    
    Args:
        task_id: The task being updated.
        progress: Progress note (e.g., 'Completed phase 1 of 3: data collection').
    
    Returns:
        Event dict.
    """
    from hermes_cli.controller_db import now_ts
    from hermes_cli.dispatcher import _event
    c = _conn()
    try:
        ts = now_ts()
        c.execute(
            "UPDATE tasks SET updated_at=? WHERE id=?",
            (ts, task_id),
        )
        _event(c, "agent_progress", task_id=task_id,
               details={"progress": progress})
        c.commit()
        return {"task_id": task_id, "progress": progress, "timestamp": ts}
    finally:
        c.close()


# ---------------------------------------------------------------------------
# CLI dispatcher — allows tools to be called via: hermes controller task <name> ...
# ---------------------------------------------------------------------------

TOOL_REGISTRY = {
    "create_task": create_task,
    "list_tasks": list_tasks,
    "get_task": get_task,
    "requeue_task": requeue_task,
    "list_pending_approvals": list_pending_approvals,
    "resolve_approval": resolve_approval,
    "set_execution_enabled": set_execution_enabled,
    "status": controller_status,
    "my_task": my_task,
    "report_completion": report_completion,
    "report_failure": report_failure,
    "request_approval": request_approval,
    "log_progress": log_progress,
}


def tool_cli(args: list[str]) -> int:
    """Handle: hermes controller task <tool_name> [args as --key=value]
    
    Args:
        args: CLI arguments after 'task' subcommand.
    
    Returns:
        Exit code.
    """
    if not args:
        print("Usage: hermes controller task <tool_name> [--key=value ...]", file=sys.stderr)
        print("Available tools:", ", ".join(sorted(TOOL_REGISTRY.keys())), file=sys.stderr)
        return 2
    
    tool_name = args[0]
    if tool_name not in TOOL_REGISTRY:
        print(f"Error: unknown tool '{tool_name}'", file=sys.stderr)
        print("Available tools:", ", ".join(sorted(TOOL_REGISTRY.keys())), file=sys.stderr)
        return 2
    
    # Parse --key=value arguments
    kwargs = {}
    for arg in args[1:]:
        if arg.startswith("--"):
            key, _, value = arg[2:].partition("=")
            key = key.replace("-", "_")
            # Try to coerce types
            if value.lower() in ("true", "false"):
                kwargs[key] = value.lower() == "true"
            elif value.isdigit():
                kwargs[key] = int(value)
            elif value.startswith("[") and value.endswith("]"):
                # Parse JSON list
                try:
                    kwargs[key] = json.loads(value)
                except json.JSONDecodeError:
                    kwargs[key] = [v.strip() for v in value[1:-1].split(",") if v.strip()]
            else:
                kwargs[key] = value
    
    try:
        result = TOOL_REGISTRY[tool_name](**kwargs)
        print(json.dumps(result, indent=2, sort_keys=True, default=str))
        return 0
    except TypeError as e:
        print(f"Error: {e}", file=sys.stderr)
        print(f"Usage: hermes controller task {tool_name} [args]", file=sys.stderr)
        return 1
    except Exception as e:
        print(f"Error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(tool_cli(sys.argv[1:]))
