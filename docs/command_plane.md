# Controller Command Plane

`1.0.0-rc8` adds a durable command inbox so orchestrators and dashboards do not write directly to workflow tables.

## Design rule

Agents, orchestrators, dashboards, and automation clients may propose actions. The controller service validates and applies those actions.

```text
client -> controller_commands -> controller service -> workflow tables/events
```

## Table

`controller_commands` contains pending, claimed, running, completed, and failed command records. Each command has:

- `command_type`
- `payload_json`
- `requested_by`
- lifecycle timestamps
- `result_json` or `error`

## Supported command types

- `task.create`
- `feature.create`
- `agent.register`
- `approval.decide`
- `project.pause`
- `project.resume`
- `task.cancel`
- `dependency.add`

## CLI submission

```bash
agent-controller submit-command \
  --type task.create \
  --requested-by orchestrator \
  --json '{"project":"Smoke","title":"Write docs","summary":"Draft docs","specialty":"coder","risk":"low","prompt":"Write docs."}'
```

Process pending commands manually:

```bash
agent-controller process-commands --limit 25
```

The long-running `run` and `service` modes process pending commands before dispatching queued tasks.

## Dashboard/API submission

Generic command endpoint:

```bash
curl -X POST http://127.0.0.1:18731/commands \
  -H 'Content-Type: application/json' \
  -d '{"command_type":"task.create","requested_by":"dashboard","payload":{"project":"Smoke","title":"Dashboard task","summary":"Created through API","specialty":"coder","risk":"low","prompt":"Do the task."}}'
```

Human approval endpoint:

```bash
curl -X POST http://127.0.0.1:18731/approvals/<approval-id>/decide \
  -H 'Content-Type: application/json' \
  -d '{"decision":"approve","by":"dashboard","note":"Approved from dashboard"}'
```

The API enqueues commands. The controller service processes them and records command results.

## Service mode

Use `agent-controller service` to run both the command/dispatcher loop and dashboard API in one process:

```bash
agent-controller --db /srv/netops-share/projects/agent-controller/controller.db service --bind 127.0.0.1:18731 --interval 10
```
