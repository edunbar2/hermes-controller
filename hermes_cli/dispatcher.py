"""Dispatcher engine for Hermes Controller v1.

Takes a task row from the DB and actually runs the corresponding hermes agent
profile by constructing a full delegation prompt and invoking it via subprocess.
"""

from __future__ import annotations

import json
import logging
import os
import sqlite3
import subprocess
import time
from typing import Any

logger = logging.getLogger(__name__)


def _now_ts() -> int:
    """Return current Unix timestamp as integer."""
    return int(time.time())


def _event(conn: sqlite3.Connection, event_type: str, *,
           task_id: str | None = None, job_id: str | None = None,
           actor: str = "controller",
           details: dict[str, Any] | None = None) -> None:
    """Insert a task_event row into the database.
    
    Args:
        conn: Active sqlite3 connection.
        event_type: The type of event to log.
        task_id: Optional task ID for this event.
        job_id: Optional job ID for this event.
        actor: Who triggered the event (default: "controller").
        details: Optional details dict to store as JSON.
    """
    details_json = json.dumps(details or {}, sort_keys=True, separators=(",", ":"))
    conn.execute(
        "INSERT INTO task_events(task_id,job_id,event_type,actor,details_json,created_at) VALUES(?,?,?,?,?,?)",
        (task_id, job_id, event_type, actor, details_json, _now_ts()),
    )


def assemble_delegation_prompt(conn: sqlite3.Connection, task_id: str) -> str:
    """Assemble a full delegation prompt for a given task.

    Fetches the task row, prompt_bundle, delegation_template, context_envelope,
    and output_schema from the DB and assembles them into one complete prompt.

    Args:
        conn: Active sqlite3 connection.
        task_id: The task ID to assemble the prompt for.

    Returns:
        The assembled prompt string ready to be sent to an agent.

    Raises:
        ValueError: If the task does not exist.
    """
    # Step 1: Get the task row
    task = conn.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone()
    if not task:
        raise ValueError(f"task not found: {task_id}")

    task = dict(task)

    # Step 2: Fetch prompt_bundle content
    prompt_content = ""
    if task.get("prompt_bundle_id"):
        row = conn.execute(
            "SELECT content FROM prompt_bundles WHERE id=?",
            (task["prompt_bundle_id"],),
        ).fetchone()
        if row:
            prompt_content = row[0]

    # Step 3: Fetch delegation template text
    template_text = ""
    if task.get("delegation_template_id"):
        row = conn.execute(
            "SELECT template_text FROM delegation_templates WHERE id=?",
            (task["delegation_template_id"],),
        ).fetchone()
        if row:
            template_text = row[0]

    # Step 4: Fetch context_envelope and extract context_json
    envelope_context = {}
    if task.get("context_envelope_id"):
        row = conn.execute(
            "SELECT context_json FROM context_envelopes WHERE id=?",
            (task["context_envelope_id"],),
        ).fetchone()
        if row:
            envelope_context = json.loads(row[0])

    # Build replacement values from task row and envelope
    replacements = {
        "TASK_TITLE": task.get("title", ""),
        "TASK_DESCRIPTION": task.get("description", ""),
        "MISSION": envelope_context.get("mission", ""),
        "CONSTRAINTS": str(envelope_context.get("forbidden_side_effects", "")),
        "DELIVERABLE": envelope_context.get("deliverable", ""),
        "AGENT_NAME": task.get("agent_name", ""),
        "RISK_LEVEL": task.get("risk_level", ""),
    }

    # Apply replacements to the template text
    assembled_prompt = template_text
    for key, value in replacements.items():
        assembled_prompt = assembled_prompt.replace("{" + key + "}", str(value))

    # Step 5: If an output_schema exists, append output format instructions
    if task.get("output_schema_id"):
        row = conn.execute(
            "SELECT schema_json FROM output_schemas WHERE id=?",
            (task["output_schema_id"],),
        ).fetchone()
        if row:
            schema = json.loads(row[0])
            assembled_prompt += "\n\nOutput format requirements:\n"
            assembled_prompt += json.dumps(schema, indent=2)

    # Ensure we have some prompt content even if everything is empty
    if not assembled_prompt:
        assembled_prompt = prompt_content or f"Execute the following task: {task.get('title', '')}"

    # Assemble the final prompt
    parts = []
    parts.append("=" * 60)
    parts.append(f"DELEGATION PROMPT FOR {task.get('agent_name', 'agent')}")
    parts.append("=" * 60)
    parts.append("")
    parts.append("## System Instructions")
    parts.append(prompt_content)
    parts.append("")
    parts.append("## Task Details")
    parts.append(f"Title: {task.get('title', 'N/A')}")
    parts.append(f"Description: {task.get('description', 'N/A')}")
    parts.append("")
    parts.append("## Execution Template")
    parts.append(assembled_prompt)
    parts.append("")
    parts.append("=" * 60)

    return "\n".join(parts)


def dispatch_task(conn: sqlite3.Connection, task_id: str,
                  agent_profile: str = "",
                  agent_cmd: str | None = None) -> dict[str, Any]:
    """Dispatch a task to an agent via the hermes CLI.

    This function:
    1. Sets task status to 'running' with a task_started event
    2. Assembles the delegation prompt
    3. Invokes the agent via subprocess using the hermes CLI (or a custom command)
    4. Captures stdout from the agent's response
    5. Sets task status to 'completed' with the stdout as summary
    6. If the agent fails or returns nothing, sets status to 'failed'
    7. Logs a task_event for each transition

    Args:
        conn: Active sqlite3 connection.
        task_id: The task ID to dispatch.
        agent_profile: The agent profile name. If empty, reads from DB.
        agent_cmd: Optional path to a custom agent command/script.
            If set, this command is invoked instead of the default hermes CLI.
            The assembled prompt is piped to stdin.

    Returns:
        A dict with task_id, status, summary, and any error info.

    Raises:
        ValueError: If the task does not exist or is in a terminal state.
    """
    task = conn.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone()
    if not task:
        raise ValueError(f"task not found: {task_id}")

    task = dict(task)
    
    terminal_states = {"completed", "failed", "cancelled", "superseded"}
    if task["status"] in terminal_states:
        raise ValueError(f"task is already in terminal state: {task_id}")

    agent_name = agent_profile or task["agent_name"]
    job_id = task["job_id"]

    # Set task to running
    ts = _now_ts()
    conn.execute(
        "UPDATE tasks SET status='running', started_at=?, updated_at=? WHERE id=?",
        (ts, ts, task_id),
    )
    _event(conn, "task_started", task_id=task_id, job_id=job_id,
           details={"agent": agent_name, "dispatch_source": "dispatcher"})

    # Assemble the delegation prompt
    assembled_prompt = assemble_delegation_prompt(conn, task_id)
    logger.info("Dispatching task %s to agent %s", task_id, agent_name)

    # Compute profile name for default hermes CLI invocation
    profile_name = agent_name.lower()

    # Invoke agent via hermes CLI or custom agent_cmd
    stdout_text = ""
    exit_code = None

    try:
        if agent_cmd:
            # Use custom agent command (e.g., a mock script for testing)
            logger.info("Using custom agent command: %s for task %s", agent_cmd, task_id)
            # For Python scripts, prefix with python3
            cmd_parts: list[str] = [agent_cmd]
            if agent_cmd.endswith(".py"):
                cmd_parts = ["python3", agent_cmd]
            result = subprocess.run(
                cmd_parts,
                input=assembled_prompt,
                capture_output=True,
                text=True,
                timeout=300,
            )
        else:
            # Default: run the hermes CLI with the profile
            # Build child environment with real user home + controller DB root
            child_env = os.environ.copy()
            child_env["HERMES_CONTROLLER_ROOT"] = "/home/edunbar/.hermes"
            if "HOME" not in child_env or child_env["HOME"].startswith("/home/edunbar/.hermes/profile"):
                child_env["HOME"] = "/home/edunbar"

            result = subprocess.run(
                ["hermes", "--profile", profile_name, "chat", "--query", assembled_prompt, "-Q", "--accept-hooks"],
                input=None,
                capture_output=True,
                text=True,
                timeout=300,
                env=child_env,
            )
        exit_code = result.returncode
        
        # Prefer stdout, fallback to stderr
        if result.stdout.strip():
            stdout_text = result.stdout.strip()
        elif result.stderr.strip():
            stdout_text = result.stderr.strip()

    except subprocess.TimeoutExpired:
        stdout_text = ""
        logger.error("Agent invocation timed out for task %s", task_id)
    except FileNotFoundError:
        stdout_text = ""
        logger.error("hermes CLI not found in PATH")
    except Exception as exc:
        stdout_text = ""
        logger.error("Agent invocation failed for task %s: %s", task_id, exc)

    # Update task status based on result
    ts = _now_ts()
    
    if exit_code == 0 and stdout_text:
        conn.execute(
            "UPDATE tasks SET status='completed', summary=?, completed_at=?, updated_at=? WHERE id=?",
            (stdout_text, ts, ts, task_id),
        )
        _event(conn, "task_completed", task_id=task_id, job_id=job_id,
               details={"agent": agent_name, "stdout_length": len(stdout_text)})
        conn.commit()
        return {
            "task_id": task_id,
            "status": "completed",
            "summary": stdout_text[:200] + ("..." if len(stdout_text) > 200 else ""),
        }
    else:
        if exit_code == 0:
            failure_reason = "agent returned empty output"
        else:
            failure_reason = f"agent failed with exit code {exit_code}"
        
        conn.execute(
            "UPDATE tasks SET status='failed', summary=?, updated_at=? WHERE id=?",
            (failure_reason[:500], ts, task_id),
        )
        _event(conn, "task_failed", task_id=task_id, job_id=job_id,
               details={"agent": agent_name, "reason": failure_reason})
        conn.commit()
        return {
            "task_id": task_id,
            "status": "failed",
            "error": failure_reason,
        }
