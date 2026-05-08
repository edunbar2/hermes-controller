# Agentic Controller 1.0.0-rc9

A local-first asynchronous workflow controller for delegating project work to agent adapters, with durable SQLite state, leases, review/approval gates, security policy, artifact tracking, conservative Git integration, Hermes support, and a dashboard/control API.

This release is marked **1.0.0-rc9** because it adds the command plane and service mode needed for orchestrator/dashboard control. Validate locally before treating it as final 1.0.0.


## Configuration

`1.0.0-rc9` adds a config-first runtime model for service installs. The controller now loads settings with this precedence:

```text
built-in defaults < config file < environment variables < CLI flags
```

Config discovery order:

```text
--config <path>
AGENT_CONTROLLER_CONFIG
./agent-controller.toml
./config/agent-controller.toml
/etc/agent-controller/config.toml
```

An example config is provided at:

```text
config/agent-controller.example.toml
```

For production installs, copy it to:

```bash
sudo mkdir -p /etc/agent-controller /var/lib/agent-controller
sudo cp config/agent-controller.example.toml /etc/agent-controller/config.toml
sudo nano /etc/agent-controller/config.toml
```

Important settings:

```toml
db_path = "/var/lib/agent-controller/controller.db"
api_bind = "127.0.0.1:18731"
poll_interval_seconds = 10
controller_id = "agent-controller-host"
hermes_command = "hermes"
default_project_root = "/srv/netops-share/projects"
run_root = "/var/lib/agent-controller/runs"
```

For local tests, you can still override the DB path:

```bash
target/release/agent-controller --db ./controller.db init-db
```

But for service mode, prefer:

```bash
target/release/agent-controller --config /etc/agent-controller/config.toml service
```

## Build

```bash
cd /srv/netops-share/projects/agent-controller
cargo fmt
cargo check
cargo test
cargo build --release
```

Binary:

```bash
target/release/agent-controller
```

## Service model

The intended production pattern is:

```text
orchestrator/dashboard -> controller command plane -> controller service -> SQLite workflow state -> dispatcher -> agents
```

The orchestrator and dashboard should not write directly to core workflow tables. They should submit commands through the CLI or HTTP API. The service validates and applies those commands, records events, and dispatches eligible work.

Start the all-in-one service process manually:

```bash
target/release/agent-controller \
  --config /etc/agent-controller/config.toml \
  service
```

This runs both the controller loop and the dashboard/control API.

## systemd

A service file is provided at:

```text
deploy/agent-controller.service
```

Install it:

```bash
sudo cp deploy/agent-controller.service /etc/systemd/system/agent-controller.service
sudo systemctl daemon-reload
sudo systemctl enable --now agent-controller.service
journalctl -u agent-controller.service -f
```

Edit `User=`, `Group=`, and paths if your deployment differs.

## Quick local smoke test with mock adapter

```bash
cd /srv/netops-share/projects/agent-controller
rm -f controller.db controller.db-shm controller.db-wal
cargo run -- init-db
cargo run -- create-project --name Smoke --root /srv/netops-share/projects/agent-controller/smoke-project
cargo run -- register-agent --name mock-coder --specialty coder --adapter mock
cargo run -- register-agent --name orchestrator --specialty orchestrator --adapter mock
cargo run -- create-task --project Smoke --title "Create README draft" --summary "Draft docs" --specialty coder --risk low --prompt "Create a README draft."
cargo run -- run-once
cargo run -- list-tasks
cargo run -- events --limit 20
```

Expected: the implementation task moves to `review_queued`, a review task is created for the orchestrator, and events are recorded. Run `cargo run -- run-once` again to let the mock orchestrator review task complete.

## Command plane

Submit a command through CLI:

```bash
cargo run -- submit-command \
  --type task.create \
  --requested-by orchestrator \
  --json '{"project":"Smoke","title":"CLI command task","summary":"Created through command inbox","specialty":"coder","risk":"low","prompt":"Create a short note."}'
```

Process command inbox manually:

```bash
cargo run -- process-commands --limit 25
cargo run -- list-commands --all
```

The long-running `run` and `service` modes process commands automatically before dispatching tasks.

Supported command types:

- `task.create`
- `feature.create`
- `agent.register`
- `approval.decide`
- `project.pause`
- `project.resume`
- `task.cancel`
- `dependency.add`

## Dashboard/control API

Start API only:

```bash
cargo run -- serve-api --bind 127.0.0.1:18731
```

Start API + controller loop:

```bash
cargo run -- service --bind 127.0.0.1:18731 --interval 10
```

Read endpoints:

- `GET /health`
- `GET /projects`
- `GET /tasks`
- `GET /tasks/:id`
- `GET /agents`
- `GET /approvals`
- `GET /events?limit=50`
- `GET /commands?all=true`
- `GET /commands/:id`

Write/control endpoints enqueue commands:

- `POST /commands`
- `POST /tasks`
- `POST /approvals/:id/decide`
- `POST /projects/:id/pause`
- `POST /projects/:id/resume`
- `POST /tasks/:id/cancel`

Example dashboard task creation:

```bash
curl -X POST http://127.0.0.1:18731/tasks \
  -H 'Content-Type: application/json' \
  -d '{"project":"Smoke","feature":null,"title":"Dashboard task","summary":"Created from API","specialty":"coder","risk":"low","prompt":"Do the task.","acceptance_criteria":"Return a structured result.","stage":"implementation","priority":0}'
```

Example dashboard approval:

```bash
curl -X POST http://127.0.0.1:18731/approvals/<approval-id>/decide \
  -H 'Content-Type: application/json' \
  -d '{"decision":"approve","by":"dashboard","note":"Approved from dashboard"}'
```

## Hermes adapter setup

Register a Hermes-backed agent. The adapter calls:

```text
hermes --profile <agent-name-lowercase> chat --query <assembled prompt> -Q --accept-hooks
```

Example:

```bash
cargo run -- register-agent --name Hermione --specialty coder --adapter hermes --capability coding.rust
cargo run -- register-agent --name Orchestrator --specialty orchestrator --adapter hermes --capability planning --capability review
cargo run -- agent-health --agent Hermione
```

Hermes output may be plain text or JSON. JSON is preferred and should match:

```json
{
  "status": "success",
  "summary": "what was done",
  "artifacts": [],
  "files_created": [],
  "files_modified": [],
  "commands_run": [],
  "risks_found": [],
  "followup_recommendations": []
}
```

## Important commands

```bash
cargo run -- doctor
cargo run -- check-db
cargo run -- list-projects
cargo run -- list-agents
cargo run -- list-tasks
cargo run -- list-approvals
cargo run -- list-commands --all
cargo run -- process-notifications
cargo run -- process-commands
cargo run -- recover-expired-leases
cargo run -- service --bind 127.0.0.1:18731 --interval 10
```

## Security policy

High and critical risk tasks require approval before dispatch. Read-only risk denies writes. Network-like commands are denied by default. Policy can be set as JSON:

```bash
cargo run -- set-project-policy --project Smoke --json '{"allowed_paths":[],"forbidden_paths":["/home"],"allowed_commands":[],"forbidden_commands":["rm -rf","mkfs"],"network_allowed":false,"write_allowed":true,"max_runtime_seconds":900,"max_output_bytes":1048576,"require_approval_before_dispatch":false,"sandbox_mode":"local_guarded"}'
```

## Release status

Implemented as 1.0.0-rc9:

- SQLite workflow engine
- task leases and recovery
- append-only events
- mock, Hermes, and process adapters
- review and approval gates
- security policy enforcement
- artifact/file/command audit persistence
- feature and conservative Git workflows
- dashboard/control HTTP API
- durable controller command inbox
- service mode running API and controller loop together
- systemd deployment file
- operational commands: doctor, backup, check-db, pause/resume, cancel, recover leases

Validate locally before treating this as final 1.0.0.


## rc10 hardening notes

The rc10 release incorporates review feedback from an independent project assessment:

- Default one-active-task-per-agent enforcement now honors `max_concurrent_tasks` for leased/running tasks.
- High/critical tasks use two approval markers: `dispatch_approved_at` and `completion_approved_at`.
- Review tasks must return a structured `review_decision` (`approved`, `needs_revision`, `rejected`, or `human_review_required`).
- Hermes no longer auto-accepts hooks unless explicitly enabled in config.
- The dashboard/control API no longer uses permissive CORS and can require `X-Agent-Controller-Token` when `api_write_token` is configured.
- Policy path checks now use normalized `Path::starts_with` instead of raw string prefix matching.

Security policy remains advisory/post-run unless the host also provides OS/container sandboxing. For production, run the controller under a restricted service account and keep the API bound to localhost or behind an authenticated reverse proxy.


## Local port plan

The default API/command-plane bind is `127.0.0.1:18731`. See `docs/port_plan.md` for the reserved `18700-18799` local project port space.
