# Milestone Status

## 0.1 Foundation
Complete: schema, projects, agents, tasks, leases, event log, mock adapter, CLI, tests.

## 0.2 Review and approvals
Complete: review records, review task creation, approval queue, notification outbox.

## 0.3 Feature and Git lifecycle
Complete: features, branch metadata, git init/branch/commit recording, conservative merge command.

## 0.4 Security policy
Complete: project/task policies, risk gates, read-only enforcement, command/path/network/output checks.

## 0.5 Real adapters
Complete: Hermes adapter and generic process adapter.

## 0.6 API/dashboard layer
Complete: read endpoints plus rc4 write/control endpoints that enqueue controller commands.

## 0.7 Orchestrator workflow
Complete in initial form: orchestrator and dashboard submit workflow-safe commands through the durable command inbox. Completed normal tasks create orchestrator review tasks; review task success approves parent task. More advanced multi-task planning expansion remains a future enhancement.

## 0.8 Test/review/merge gates
Partially complete: review gates and conservative Git merge command exist. Test/lint/security command automation should be expanded after compile validation.

## 0.9 Hardening and operations
Complete: doctor, check-db, backup, pause/resume, cancel, recover-expired-leases, run directories, systemd service file, and all-in-one service mode.

## 1.0.0-rc9
Feature surface implemented with the added command plane:

- `controller_commands` table
- command processing worker in the controller loop
- command submission CLI
- command list/status CLI
- dashboard write endpoints that enqueue commands
- all-in-one `service` subcommand running API and controller loop
- systemd unit for compiled deployment

Requires local `cargo fmt`, `cargo check`, `cargo test`, and Hermes integration validation before final 1.0.0.


## rc7 Config-first runtime
Complete: TOML config file support, config discovery, env/CLI override precedence, `/opt`-oriented systemd units, and configurable Hermes command path.
