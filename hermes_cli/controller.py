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

    p_task = sub.add_parser("add-task", help="Add a planning task to an agent queue")
    p_task.add_argument("job_id", metavar="JOB_ID")
    p_task.add_argument("title", metavar="TITLE")
    p_task.add_argument("--agent", required=True, choices=sorted(db.DEFAULT_AGENT_PROFILES.keys()))
    p_task.add_argument("--description", default=None)
    p_task.add_argument("--priority", type=int, default=0)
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
        print("Usage: hermes controller {init,status,create-job,add-task,next,complete,board}", file=sys.stderr)
        return 2
    except ValueError as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1
