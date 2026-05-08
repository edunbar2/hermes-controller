# Architecture

The controller is a Rust async runtime with a SQLite-backed durable workflow engine. The dispatcher is intentionally only one subsystem. State is stored in first-class project, feature, task, attempt, event, artifact, review, approval, notification, Git, and policy tables.

## Runtime workers

1. Scheduler/dispatcher: leases eligible queued tasks and invokes an agent adapter.
2. Review workflow: creates orchestrator review tasks for normal completed work.
3. Approval workflow: blocks high/critical or policy-gated work until user decision.
4. Lease recovery: marks expired leased/running tasks as timed out.
5. Notification outbox: durable queue for user-facing approval notices.
6. API server: read-focused dashboard endpoints.

## Agent adapters

- `mock`: deterministic local testing.
- `hermes`: calls `hermes --profile <agent> chat --query <prompt> -Q`. `--accept-hooks` is disabled by default and is only appended when `hermes_accept_hooks = true` or `AGENT_CONTROLLER_HERMES_ACCEPT_HOOKS=true`.
- `process`: executes a configured shell command template.

## Safety model

Security policy is evaluated before dispatch and after adapter return. High/critical risk tasks require pre-dispatch approval. Read-only tasks deny write results. Network-like commands are denied by default.
