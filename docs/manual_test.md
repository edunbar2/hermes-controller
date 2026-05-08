# Manual Test Plan for 1.0.0-rc8

Run from the repository root after copying the project to `/srv/netops-share/projects/agent-controller`.

## 1. Compile and unit test

```bash
cargo fmt
cargo check
cargo test
cargo build --release
```

## 2. Mock workflow

```bash
rm -f controller.db*
cargo run -- init-db
cargo run -- create-project --name Smoke --root /srv/netops-share/projects/agent-controller/smoke-project
cargo run -- register-agent --name mock-coder --specialty coder --adapter mock
cargo run -- register-agent --name orchestrator --specialty orchestrator --adapter mock
cargo run -- create-task --project Smoke --title "Create README draft" --summary "Draft docs" --specialty coder --risk low --prompt "Create a README draft."
cargo run -- run-once
cargo run -- list-tasks
cargo run -- run-once
cargo run -- list-tasks
cargo run -- events --limit 30
```

Expected: first run completes agent work and creates a review task. Second run completes the mock review.

## 3. High-risk approval gate

```bash
cargo run -- create-task --project Smoke --title "Dangerous change" --summary "Needs approval" --specialty coder --risk high --prompt "Propose a dangerous action."
cargo run -- run-once
cargo run -- list-approvals
cargo run -- process-notifications
```

Expected: task is not dispatched; an approval request exists. Approve it:

```bash
cargo run -- decide-approval --id <approval-id> --decision approve --note "Approved test dispatch"
cargo run -- run-once
```

## 4. Hermes adapter

```bash
cargo run -- register-agent --name Hermione --specialty coder --adapter hermes --capability coding.rust
cargo run -- agent-health --agent Hermione
cargo run -- create-task --project Smoke --title "Hermes smoke" --summary "Test Hermes adapter" --specialty coder --risk low --prompt "Return a short JSON success result."
cargo run -- run-once
```

Expected: `hermes --profile hermione` is invoked from the project root.

## 5. API

```bash
cargo run -- serve-api --bind 127.0.0.1:18731
curl http://127.0.0.1:18731/health
curl http://127.0.0.1:18731/tasks
```
