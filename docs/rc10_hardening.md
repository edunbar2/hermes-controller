# 1.0.0-rc11 Hardening Notes

This release addresses the independent review findings against rc9.

## Fixed / improved

- Enforced one-active-task-per-agent by checking `max_concurrent_tasks` against leased/running tasks before leasing.
- Added an atomic lease guard so a task is only assigned if the selected agent is still under its concurrency limit.
- Added structured review decisions through `AgentResult.review_decision` and `AgentResult.review_notes`.
- Review tasks must now return one of: `approved`, `needs_revision`, `rejected`, or `human_review_required`.
- Generic successful review output no longer silently approves a parent task.
- Added second-stage high-risk completion approval. High/critical work now requires dispatch approval before execution and completion approval before review/finalization.
- Added retry guard using `attempt_count >= max_attempts` to stop exhausted tasks from being leased indefinitely.
- Replaced string-prefix path policy checks with `Path::starts_with` after lexical normalization.
- Disabled Hermes `--accept-hooks` by default. It can be explicitly re-enabled through config or environment.
- Removed permissive CORS from the API.
- Added optional dashboard/control API write token via `api_write_token` / `AGENT_CONTROLLER_API_WRITE_TOKEN`.

## Remaining limitations

- The controller still cannot fully sandbox Hermes or arbitrary process adapters. Policy enforcement validates pre-dispatch approval state and post-run reported results, but a real host sandbox is required for hard enforcement.
- The path normalization is lexical and not a complete filesystem sandbox. Use containers, restricted users, AppArmor/SELinux, or filesystem permissions for high-risk deployments.
- Retry behavior is still conservative. Exhausted tasks are failed rather than automatically retried forever.
