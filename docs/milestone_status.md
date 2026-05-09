# Milestone Status

Updated: 2026-05-09
Branch: `feat/worktree-pipeline-m1`
Repo: `/srv/netops-share/projects/agent-controller`

## 0.1 Foundation

Complete: schema, projects, agents, tasks, leases, event log, mock adapter, CLI, tests.

## 0.2 Review and approvals

Complete: review records, review task creation, approval queue, notification outbox.

## 0.3 Feature and Git lifecycle

Complete: features, branch metadata, git init/branch/commit recording, conservative merge command, and controller-owned task worktree refs.

## 0.4 Security policy

Complete: project/task policies, risk gates, read-only enforcement, command/path/network/output checks.

## 0.5 Real adapters

Complete: Hermes adapter and generic process adapter. Both now run from a task worktree when `DispatchUnit.worktree_path` is present; the process adapter also supports `{worktree_path}` template substitution.

## 0.6 API/dashboard layer

Complete: read endpoints plus rc4 write/control endpoints that enqueue controller commands. Worktree refs are queryable through existing CLI/DB surfaces; dashboard-specific active-worktree/progress widgets remain a future UI enhancement.

## 0.7 Orchestrator workflow

Complete in initial form: orchestrator and dashboard submit workflow-safe commands through the durable command inbox. Completed normal tasks create orchestrator review tasks; review task success approves parent task. Worktree-backed coder task approval now triggers local squash merge into the feature branch.

## 0.8 Test/review/merge gates

Complete for local worktree pipeline:

- Coder tasks targeting a git repo are blocked unless they have a `feature_id`, preventing unisolated repository mutation.
- First coder dispatch for a feature creates/uses the feature branch from the project default branch.
- Each coder task gets a `task/<task_id>` branch and isolated worktree under the controller state directory `.worktrees/<task_id>`.
- Agent output captures review artifacts under the controller state run directory, including `agent.diff` and `agent.diffstat`.
- Diff capture includes untracked files, not only already-tracked modifications.
- Changed file paths from git diff are persisted into `file_changes`.
- Review approval commits dirty worktree changes, rebases the task branch onto the current feature branch, squash-merges into the feature branch, records the resulting commit in `task_commits`, marks the worktree ref `merged`, and garbage-collects the task worktree.
- If approval-time merge/rebase fails, the parent task transitions to `needs_revision` with the merge error recorded.
- When all non-review tasks in a feature are completed/cancelled, the feature `merge_status` becomes `ready_for_pr`.

Remaining future enhancement: automatic GitHub push/PR creation is not enabled in this change. That remains intentionally separate because it performs remote side effects and needs explicit deployment/credential review.

## 0.9 Hardening and operations

Complete: doctor, check-db, backup, pause/resume, cancel, recover-expired-leases, run directories, systemd service file, and all-in-one service mode.

Worktree operations now use a process-global per-repository mutex for worktree create/remove and approval-time squash merge paths, so concurrent controller workers do not race git worktree mutations against the same source repo.

## Worktree pipeline milestone status

### M1 — Worktree lifecycle

Complete.

Implemented/verified:

- `git_ops` worktree create/list/remove/diff/clean helpers.
- State-dir layout: `<db_parent>/.worktrees/<task_id>`.
- `git_refs` rows track `task_id`, `branch_name`, `worktree_path`, `base_ref`, `base_commit`, `head_commit`, and `status`.
- CLI: `agent-controller worktree create|list|remove|diff`.
- Per-repo mutex for git worktree mutation paths.
- Integration tests cover isolated worktrees and cleanup.

### M2 — Feature branch mapping

Complete for local controller flow.

Implemented/verified:

- Dispatch creates/uses the feature branch on first coder task execution.
- Task worktrees branch from the feature branch.
- Coder tasks without `feature_id` are blocked for git repos.
- Feature `merge_status` moves through `in_progress` and then `ready_for_pr` when implementation work is complete.

Not implemented in this change: a separate nested `feature start|status|finalize` CLI namespace. Current feature operations remain the existing `create-feature`, `list-features`, `update-feature-status`, and `merge-feature` commands.

### M3 — Diff capture + review pipeline

Complete for local review flow.

Implemented/verified:

- Dispatcher captures `agent.diff` and `agent.diffstat` after agent execution.
- Artifacts and file changes are persisted for review.
- Untracked files are represented in synthetic diff output so newly created files are reviewable before commit.
- Existing review task flow drives approval/needs-revision/rejection state transitions.

### M4 — Squash merge into feature branch

Complete for local approved-task flow.

Implemented/verified:

- Approval commits dirty worktree contents if needed.
- Approval rebases the task branch onto the current feature branch before squash merge.
- Approval squash-merges `task/<task_id>` into the feature branch using a structured commit message.
- `task_commits` records the squash commit.
- `git_refs.status` becomes `merged`.
- Task transitions to `completed` only after merge succeeds.

### M5 — Multi-coder concurrency

Partially complete and locally verified.

Implemented/verified:

- Per-repo git operation locking prevents concurrent worktree add/remove/merge races.
- Regression test covers two isolated coder task branches merging into one feature branch after both tasks complete independently.

Remaining future enhancement:

- Config/CLI workflow to raise specific production agent concurrency values after operational approval.
- Heuristic path-overlap warning from prompts/acceptance criteria.
- Larger 5-task/3-agent smoke once deployed service concurrency is intentionally enabled.

### M6 — Feature completion + GitHub push

Feature completion detection is complete; remote PR creation is deferred.

Implemented:

- Feature transitions to `ready_for_pr` when all implementation tasks are complete/cancelled.

Deferred by design:

- `git push` and `gh pr create`, because they require remote repository side effects and credential-bearing runtime context. Those should go through Aegis/user approval before deployment.

### M7 — Cleanup + audit

Partially complete.

Implemented/verified:

- Merged task worktrees are removed after successful approval-time squash merge.
- `worktree list` shows no active worktree refs after a completed smoke run.
- `worktree list --all` preserves merged audit rows.
- `check-db` passes after smoke.

Remaining future enhancement:

- Doctor subchecks for orphaned worktree directories, branches with no `git_refs` row, and `git_refs` rows with missing on-disk worktrees.
- Periodic stale-worktree prune with a grace window.
- Dashboard active-worktree count and feature progress bars.

## 1.0.0-rc11 validation

Local verification completed 2026-05-09:

- `cargo fmt --check` — pass
- `cargo check` — pass, with two pre-existing/non-blocking dead-code warnings (`ControllerConfig::db_path`, `Database::find_agent_for_specialty`)
- `cargo test` — pass
- `cargo build` — pass
- `cargo build --release` — pass
- Safe CLI smoke on a temporary repo/db — pass:
  - init DB
  - create project/feature
  - register process coder
  - run coder task in isolated worktree
  - confirm `worktree list` active row
  - confirm `worktree diff --stat` includes newly created untracked file
  - register mock orchestrator
  - approve/merge via second `run-once`
  - confirm no active worktree refs remain
  - confirm merged audit row remains with `worktree list --all`
  - confirm task completed, file exists on feature branch, and `check-db` reports `ok`

## Deployment status

Not deployed/installed in this update. The release binary was built at `target/release/agent-controller`, but replacing `/home/edunbar/.local/bin/agent-controller` and restarting the user service are production-impacting operations and should be explicitly approved before execution.
