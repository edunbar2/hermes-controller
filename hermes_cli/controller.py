"""CLI surface for planning-only Hermes Controller v0."""

from __future__ import annotations

import argparse
import json
import sys
from typing import Any

from hermes_cli import controller_db as db


def _emit(data: Any, as_json: bool) -> None:
    if as_json:
        print(json.dumps(data, indent=2, sort_keys=True))
    else:
        if isinstance(data, dict):
            for key, value in data.items():
                print(f"{key}: {value}")
        elif isinstance(data, list):
            for item in data:
                if isinstance(item, dict):
                    for key, value in item.items():
                        print(f"  {key}: {value}")
                else:
                    print(f"  {item}")
        else:
            print(data)


def build_parser(parent_subparsers: argparse._SubParsersAction) -> argparse.ArgumentParser:
    parser = parent_subparsers.add_parser(
        "controller",
        help="Planning-only Hermes Controller v0 workflow DB",
        description=(
            "Local SQLite planning-only controller. It stores jobs, tasks, "
            "events, dependencies, approvals, prompt/context refs, and read-only "
            "board projections. Execution-capable behavior is disabled."
        ),
    )
    sub = parser.add_subparsers(dest="controller_action")

    p_init = sub.add_parser("init", help="Initialize the controller DB")
    p_init.add_argument("--json", action="store_true")

    p_status = sub.add_parser("status", help="Show controller status")
    p_status.add_argument("--json", action="store_true")

    p_job = sub.add_parser("create-job", help="Create a controller job")
    p_job.add_argument("title", metavar="TITLE")
    p_job.add_argument("--description", default=None)
    p_job.add_argument("--priority", type=int, default=0)
    p_job.add_argument("--risk-level", choices=sorted(db.VALID_RISK_LEVELS), default="planning")
    p_job.add_argument("--json", action="store_true")

    p_task = sub.add_parser("add-task", help="Add a task to an agent queue")
    p_task.add_argument("job_id", metavar="JOB_ID")
    p_task.add_argument("title", metavar="TITLE")
    p_task.add_argument("--agent", required=True, choices=sorted(db.DEFAULT_AGENT_PROFILES.keys()))
    p_task.add_argument("--description", default=None)
    p_task.add_argument("--priority", type=int, default=0)
    p_task.add_argument("--risk-level", default="low", choices=sorted(db.VALID_RISK_LEVELS))
    p_task.add_argument("--depends-on", action="append", default=[], metavar="TASK_ID")
    p_task.add_argument("--obsidian-artifact", action="append", default=[], metavar="PATH")
    p_task.add_argument("--json", action="store_true")

    p_next = sub.add_parser("next", help="Assign the next ready planning task for an agent")
    p_next.add_argument("--agent", required=True, choices=sorted(db.DEFAULT_AGENT_PROFILES.keys()))
    p_next.add_argument("--json", action="store_true")

    p_complete = sub.add_parser("complete", help="Complete a planning task and record artifact refs")
    p_complete.add_argument("task_id", metavar="TASK_ID")
    p_complete.add_argument("--summary", required=True)
    p_complete.add_argument("--artifact", action="append", default=[], metavar="PATH")
    p_complete.add_argument("--json", action="store_true")

    p_board = sub.add_parser("board", help="Read-only dashboard/Kanban projection")
    p_board.add_argument("--json", action="store_true")

    p_dispatch = sub.add_parser("dispatch", help="Dispatch next ready task for an agent")
    p_dispatch.add_argument("--agent", required=True)
    p_dispatch.add_argument("--json", action="store_true")

    p_dispatch_all = sub.add_parser("dispatch-all", help="Dispatch next ready task for all agents")
    p_dispatch_all.add_argument("--json", action="store_true")

    p_approve = sub.add_parser("approve", help="Resolve an approval request")
    p_approve.add_argument("approval_id", metavar="APPROVAL_ID")
    p_approve.add_argument("--approve", action="store_true", help="Approve the request")
    p_approve.add_argument("--deny", action="store_true", help="Deny the request")
    p_approve.add_argument("--approver", default="operator")
    p_approve.add_argument("--note", default="")
    p_approve.add_argument("--json", action="store_true")

    p_approvals = sub.add_parser("approvals", help="List pending approval requests")
    p_approvals.add_argument("--json", action="store_true")

    p_synthesize = sub.add_parser("synthesize", help="Synthesize a completed job")
    p_synthesize.add_argument("job_id", metavar="JOB_ID")
    p_synthesize.add_argument("--json", action="store_true")

    p_set_exec = sub.add_parser("set-execution", help="Toggle execution enabled")
    p_set_exec.add_argument("enabled", choices=["true", "false"])
    p_set_exec.add_argument("--json", action="store_true")

    p_prompts = sub.add_parser("prompts", help="Show assembled delegation prompt for a task")
    p_prompts.add_argument("task_id", metavar="TASK_ID")

    p_task_tools = sub.add_parser("task", help="Execute a controller task tool (for profiles)")
    p_task_tools.add_argument("tool_name", metavar="TOOL",
                        choices=sorted(["create_task","list_tasks","get_task","requeue_task","list_pending_approvals","resolve_approval","set_execution_enabled","status","my_task","report_completion","report_failure","request_approval","log_progress"]),
                        help="Task tool to invoke")
    p_task_tools.add_argument("args", nargs=argparse.REMAINDER, default=[],
                        help="Tool arguments as --key=value")

    return parser


def controller_command(args: argparse.Namespace) -> int:
    action = getattr(args, "controller_action", None)
    try:
        if action == "init":
            _emit(db.init_db(), getattr(args, "json", False))
            return 0
        if action == "status":
            _emit(db.status(), getattr(args, "json", False))
            return 0
        if action == "create-job":
            job = db.create_job(args.title, args.description, args.priority, args.risk_level)
            _emit(job if args.json else f"created job {job['id']}: {job['title']}", args.json)
            return 0
        if action == "add-task":
            task = db.add_task(
                args.job_id,
                args.title,
                agent=args.agent,
                description=args.description,
                priority=args.priority,
                risk_level=args.risk_level,
                depends_on=args.depends_on,
                obsidian_artifacts=args.obsidian_artifact,
            )
            _emit(task if args.json else f"created task {task['id']} ({task['status']}) for {task['agent_name']}: {task['title']}", args.json)
            return 0
        if action == "next":
            task = db.next_task(args.agent)
            payload = task or {"task": None, "message": "no ready task"}
            _emit(payload if args.json else (f"assigned task {task['id']}: {task['title']}" if task else "no ready task"), args.json)
            return 0
        if action == "complete":
            result = db.complete_task(args.task_id, args.summary, args.artifact)
            _emit(result if args.json else f"completed task {args.task_id}", args.json)
            return 0
        if action == "board":
            # Projection only: no scheduling/assignment side effects.
            _emit(db.board_projection(), True if args.json else False)
            return 0
        if action == "dispatch":
            result = db.dispatch_next_for_agent(args.agent)
            payload = result or {"agent": args.agent, "message": "no ready task"}
            _emit(payload if args.json else (f"dispatched task for {args.agent}" if result else f"no ready task for {args.agent}"), args.json)
            return 0
        if action == "dispatch-all":
            results = []
            for agent_name in db.DEFAULT_AGENT_PROFILES:
                result = db.dispatch_next_for_agent(agent_name)
                if result:
                    results.append({"agent": agent_name, "task": result.get("task")})
            _emit(results if args.json else (f"dispatched {len(results)} task(s)" if results else "no ready tasks"), args.json)
            return 0
        if action == "approve":
            approval_id = args.approval_id
            if args.approve:
                result = db.resolve_approval(approval_id, approved=True, approver=args.approver, note=args.note)
                msg = f"approved {approval_id}"
            elif args.deny:
                result = db.resolve_approval(approval_id, approved=False, approver=args.approver, note=args.note)
                msg = f"denied {approval_id}"
            else:
                print("Error: use --approve or --deny", file=sys.stderr)
                return 2
            _emit(result if args.json else msg, args.json)
            return 0
        if action == "approvals":
            pending = db.list_pending_approvals()
            _emit(pending if args.json else (f"{len(pending)} pending approval(s)",), args.json)
            return 0
        if action == "synthesize":
            result = db.synthesize_job(args.job_id)
            _emit(result if args.json else result["synthesis_text"], args.json)
            return 0
        if action == "set-execution":
            enabled = args.enabled.lower() == "true"
            result = db.set_execution_enabled(enabled)
            _emit(result if args.json else f"execution_enabled set to {enabled}", args.json)
            return 0
        if action == "prompts":
            prompt_text = db.get_assembled_prompt_for_task(args.task_id)
            print(prompt_text)
            return 0
        if action == "task":
            from hermes_cli.task_tools import tool_cli
            # Strip leading '--' from each arg and handle --key=value format
            raw_args = [a.lstrip('-') for a in (args.args or [])]
            return tool_cli([args.tool_name] + raw_args)
        print("Usage: hermes controller {init,status,create-job,add-task,next,complete,board,dispatch,dispatch-all,approve,approvals,synthesize,set-execution,prompts}", file=sys.stderr)
        return 2
    except ValueError as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1

