# Hephaestus Implementation Plan — Hermes Controller v1
# Target: add execution dispatch, agent handoff, approval gates, synthesis
# Date: 2026-05-05
# Prepared by: Hermione for Hephaestus (qwen3.6-27b model)

## IMPORTANT CONTEXT FOR HEPHAESTUS
- You are working on `/home/edunbar/hermes-controller/` — a standalone repo, NOT a fork of hermes-agent.
- The existing code in `hermes_cli/controller_db.py` and `hermes_cli/controller.py` is a planning-only SQLite controller. It works. 602 lines and 117 lines respectively.
- The DB lives at `~/.hermes/controller/controller.db` with WAL mode, perms 700/600.
- Existing CLI commands: `hermes controller {init, status, create-job, add-task, next, complete, board}`
- All tests pass (7 in `tests/hermes_cli/test_controller.py`).
- There are currently 6 planning-only tasks in the DB for the pilot job.
- The code currently imports `hermes_constants.get_default_hermes_root` — this needs to be extracted so the controller repo is self-contained.
- The existing prompt bundles are just placeholders: "You are {name}. Produce planning analysis only..."

## EXISTING CODE — WHAT ALREADY WORKS
1. **Schema**: jobs, tasks, task_dependencies, task_events, artifacts, approval_requests, agent_profiles, prompt_bundles, delegation_templates, output_schemas, context_envelopes, controller_metadata
2. **Secret scanning**: `_SECRET_PATTERNS` regex list rejects API keys, tokens, etc.
3. **Obsidian vault ref validation**: artifacts must be under `/opt/obsidian_vault`
4. **Task states**: draft, queued, ready, assigned, running, waiting_for_agent, waiting_for_approval, blocked, retry_scheduled, completed, failed, cancelled, superseded
5. **Dependency tracking**: task_dependencies table, `_dependencies_complete()` check, `_recompute_task_readiness()`
6. **Queue dispatch**: `next_task(agent)` assigns next ready task, prevents double-assignment
7. **Completion**: `complete_task(task_id, summary, artifacts)` records completion and unblocks dependents
8. **Board projection**: `board_projection()` shows jobs/tasks/queues/artrovals/recent_events

## WHAT NEEDS TO BE BUILT (V0 -> V1)

### Step 1: Extract the `hermes_constants` dependency (self-contained repo)
**Problem**: `controller_db.py` imports `from hermes_constants import get_default_hermes_root` — this only works when controller_db.py lives inside the hermes-agent repo.
**Task**: 
- Create a new file `hermes_cli/constants.py` in the hermes-controller repo.
- Add a function `get_controller_root()` that returns `~/.hermes` (or reads from a `HERMES_CONTROLLER_ROOT` env var, falling back to `~/.hermes`).
- Update `controller_db.py` line 19: replace `from hermes_constants import get_default_hermes_root` with `from hermes_cli.constants import get_controller_root`.
- Update `get_controller_db_path()` on line 74-78: instead of `get_default_hermes_root() / "controller" / "controller.db"`, use `get_controller_root() / "controller" / "controller.db"`.
- This must be a small, isolated change. No other logic should change.

### Step 2: Add a dispatch engine — `hermes_cli/dispatcher.py`
**Problem**: Tasks sit in DB as `assigned` but nothing actually invokes the agent.
**Task**: Create a new module `hermes_cli/dispatcher.py` that:
- Takes a task row from the DB and actually runs the corresponding hermes agent profile.
- The dispatcher uses the `hermes` CLI to invoke the agent: `hermes --profile <profile_name_lower> run --non-interactive --stdin-prompt` or uses `delegate_task` via the hermione profile's hermes agent mechanism.
- **CRITICAL**: The dispatcher must construct a FULL verbose prompt for the agent. It must fetch the task's prompt_bundle content, delegation_template, context_envelope, and output_schema from the DB, and assemble them into one complete prompt.
- The prompt assembly function is `assemble_delegation_prompt(conn: sqlite3.Connection, task_id: str) -> str`. It should:
  1. Get the task row
  2. Fetch the prompt_bundle content by prompt_bundle_id
  3. Fetch the delegation template text by delegation_template_id
  4. Fetch the context_envelope context_json and replace template placeholders like {TASK_TITLE}, {TASK_DESCRIPTION}, {MISSION}, {CONSTRAINTS}, {DELIVERABLE} with actual values from the task row and envelope
  5. If an output_schema exists, append output format instructions
  6. Return the assembled full prompt string
- The dispatcher must:
  1. Set task status to `running` with a `task_started` event
  2. Invoke the agent via subprocess/hermes CLI
  3. Capture stdout from the agent's response
  4. Set task status to `completed` with the stdout as the summary
  5. If the agent fails or returns nothing, set status to `failed`
  6. Log a `task_event` for each transition

### Step 3: Add automatic next-task handoff in `complete_task`
**Problem**: When a task completes, the next queued task for that agent should auto-dispatch.
**Task**: In `hermes_cli/controller_db.py`, at the end of `complete_task()` (around line 532):
- After unblocking dependent tasks, check if there is a next ready task for the completing agent's profile (already has `_peek_next_ready`).
- If one exists AND `EXECUTION_ENABLED` is True, automatically assign it (change status from `ready` to `assigned`) and record a `task_auto_assigned` event.
- If `EXECUTION_ENABLED` is False, just leave it as `ready` (current planning-only behavior).
- Add a `dispatch_next_for_agent(agent_name: str) -> dict | None` function that:
  1. Calls `_peek_next_ready_readonly`
  2. If a ready task exists, updates it to `assigned` status
  3. Returns the assigned task row or None
  4. Record a `task_dispatched_auto` event with agent_name and task_id

### Step 4: Build the approval gate mechanism
**Problem**: The approval_requests table exists but is never used.
**Task**: In `controller_db.py`, add:
- `create_approval_request(task_id, job_id, action_descriptor, scope_dict, risk_level) -> dict`:
  1. Creates an approval_requests row with status='pending'
  2. Sets the task status to `waiting_for_approval`
  3. Records a `approval_requested` event
  4. Returns the approval request dict
- `resolve_approval(approval_id, approved: bool, approver: str, note: str = '') -> dict`:
  1. Validates the approval request exists and is pending
  2. Sets status to 'approved' or 'denied'
  3. Sets resolved_at timestamp, approver, resolution_note
  4. If approved: sets task status back to `assigned` (or `ready` if auto-dispatch)
  5. If denied: sets task status to `blocked`
  6. Records an `approval_resolved` event
  7. Returns the updated approval request dict
- `list_pending_approvals() -> list[dict]`: returns all pending approval requests

### Step 5: Add synthesis/aggregation
**Problem**: When all tasks in a job complete, nothing summarizes the results.
**Task**: In `controller_db.py`, add:
- `synthesize_job(job_id: str) -> dict`:
  1. Checks all tasks in the job are in a terminal state (completed/failed/cancelled)
  2. If not all terminal, raises ValueError
  3. Collects all task summaries into a list
  4. Creates a synthesis text that lists: job title, each task title + status + summary (first 200 chars of summary)
  5. Updates job status to `completed` with completed_at timestamp
  6. Records a `job_synthesized` event
  7. Returns dict with job_id, synthesis_text, task_summaries_count

### Step 6: Add the CLI commands for the new features
**Task**: In `controller.py`, add subcommands:
- `dispatch` — dispatches the next ready task for a given agent:
  - `hermes controller dispatch --agent Athena` — assigns and runs the next task for Athena
- `dispatch-all` — dispatches next ready task for ALL agents that have ready tasks
- `approve` — resolves an approval request:
  - `hermes controller approve <approval_id> --approve` or `--deny`
- `approvals` — lists pending approval requests
- `synthesize` — synthesizes a completed job:
  - `hermes controller synthesize <job_id>`
- `set-execution` — toggles execution_enabled on/off:
  - `hermes controller set-execution true` or `false`
- `prompts` — shows the assembled delegation prompt for a task:
  - `hermes controller prompts <task_id>`

### Step 7: Update `status()` to include execution_enabled flag from DB
**Task**: In `controller_db.py`, `status()` function (line 563):
- Read the `execution_enabled` value from controller_metadata instead of hardcoding False
- Return `execution_enabled` as a boolean parsed from the metadata value

### Step 8: Add proper `pyproject.toml` and test scaffolding
**Task**: Create `pyproject.toml` in the repo root:
```toml
[project]
name = "hermes-controller"
version = "0.1.0"
description = "Hermes Agent Controller - planning and execution dispatch"
requires-python = ">=3.11"

[project.scripts]
hermes-controller = "hermes_cli.controller:main"
```

**Task**: Ensure tests exist:
- `tests/__init__.py` — empty file
- `tests/test_controller_db.py` — tests for all the new functions
- Run `pytest tests/ -v` and all tests must pass

## ACCEPTANCE CRITERIA FOR THE FULL IMPLEMENTATION
1. The hermes-controller repo is self-contained (no imports from hermes-agent source).
2. `hermes controller init` works standalone.
3. `hermes controller status` shows execution_enabled=True/False from DB.
4. `hermes controller dispatch --agent Athena` actually dispatches a task (changes status to `assigned`, fires events).
5. `hermes controller approve <id> --approve` resolves an approval, unblocks the task.
6. `hermes controller synthesize <job_id>` creates a synthesis string and marks the job completed.
7. `hermes controller set-execution true/false` updates the controller DB metadata.
8. All existing tests still pass, plus new tests for new functionality.
9. `pytest tests/ -v` shows 0 failures.

## IMPORTANT CONSTRAINTS
- DO NOT modify the existing SQLite schema. The tables already exist.
- DO NOT change the behavior of existing planning-only functions. Add new functions alongside them.
- DO NOT import anything from the hermes-agent codebase. The only external dependency should be stdlib + pytest for tests.
- Keep each function focused and well-documented with docstrings.
- When in doubt, write more verbose docstrings and comments — that helps with the model size.
