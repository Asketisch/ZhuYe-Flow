#!/usr/bin/env python3
"""ZhuYe-Flow 统一测试调度器（对齐 ZhuYe-Family 测试契约）。"""

from __future__ import annotations

import argparse
import datetime as _dt
import json
import os
import platform
import shutil
import signal
import subprocess
import sys
import time
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent

sys.path.insert(0, str(HERE))
import test_registry as reg  # noqa: E402


@dataclass
class TaskResult:
    """单任务执行结果。"""

    task_id: str
    status: str
    detail: str = ""
    duration_s: float = 0.0
    command: list[str] | None = None
    log_path: str | None = None

    @property
    def ok(self) -> bool:
        return self.status in ("pass", "skip")


def _git(args: list[str]) -> str:
    try:
        out = subprocess.run(
            ["git", "-C", str(ROOT), *args],
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        return out.stdout.strip() if out.returncode == 0 else "未知"
    except Exception:
        return "未知"


def validate_registry() -> None:
    if not reg.TASKS or not reg.SUITES:
        raise RuntimeError("测试注册表或选集为空")
    for suite, ids in reg.SUITES.items():
        if not ids:
            raise RuntimeError(f"选集 {suite} 为空")
        unknown = [tid for tid in ids if tid not in reg.TASKS]
        if unknown:
            raise RuntimeError(f"选集 {suite} 引用未知任务: {unknown}")


def _builtin_shared_harness() -> tuple[str, str]:
    problems: list[str] = []
    notes: list[str] = []
    if sys.version_info < (3, 10):
        problems.append("Python 版本低于 3.10")
    for cmd in ("cargo", "python3", "node", "pnpm"):
        path = shutil.which(cmd)
        notes.append(f"{cmd}:{path or 'missing'}")
    if not shutil.which("cargo"):
        problems.append("缺少 cargo 工具链")
    if problems:
        return "infra_error", "; ".join(problems)
    return "pass", "; ".join(notes)


def run_task(task_id: str, args: argparse.Namespace) -> TaskResult:
    task = reg.TASKS[task_id]
    cov = task.get("coverage", "mapped")
    if cov == "conditional" and not task.get("enabled", False):
        return TaskResult(task_id, "skip", f"条件任务未启用: {task.get('note', '')}")

    if args.dry_run:
        return TaskResult(task_id, "skip", f"[dry-run] {task.get('command') or 'builtin'}")

    start = time.monotonic()
    if task.get("builtin") == "shared.harness":
        status, detail = _builtin_shared_harness()
        return TaskResult(task_id, status, detail, time.monotonic() - start)

    cmd = list(task["command"])
    if cmd[0].endswith(".sh"):
        bash = shutil.which("bash")
        if not bash:
            return TaskResult(task_id, "infra_error", "缺少 bash")
        cmd = [bash, *cmd]

    env = os.environ.copy()
    env.setdefault("ZHUYE_MODEL", "mock")
    for k, v in task.get("env", {}).items():
        env[k] = str(v)

    report_dir = Path(args.report_dir)
    report_dir.mkdir(parents=True, exist_ok=True)
    log_path = report_dir / f"{task_id.replace('/', '_')}.log"
    timeout = task.get("timeout_s", args.timeout)

    with open(log_path, "w", encoding="utf-8") as log:
        proc = subprocess.Popen(
            cmd,
            cwd=str(ROOT),
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
            start_new_session=os.name != "nt",
        )
        try:
            rc = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(os.getpgid(proc.pid), signal.SIGKILL)
            except OSError:
                proc.kill()
            return TaskResult(
                task_id,
                "timeout",
                f"超过超时 {timeout}s",
                time.monotonic() - start,
                cmd,
                str(log_path),
            )

    status = "pass" if rc == 0 else "fail"
    detail = task.get("note", "通过") if rc == 0 else f"退出码 {rc} (见 {log_path.name})"
    return TaskResult(task_id, status, detail, time.monotonic() - start, cmd, str(log_path))


def write_reports(report_dir: Path, results: list[TaskResult], selection: str) -> None:
    report_dir.mkdir(parents=True, exist_ok=True)
    counts: dict[str, int] = {}
    for r in results:
        counts[r.status] = counts.get(r.status, 0) + 1
    payload = {
        "schema": "zhuye-test-report/1",
        "generated_at": _dt.datetime.now().isoformat(timespec="seconds"),
        "selection": selection,
        "git_head": _git(["rev-parse", "HEAD"]),
        "git_branch": _git(["rev-parse", "--abbrev-ref", "HEAD"]),
        "os": platform.system(),
        "summary": {"total": len(results), "counts": counts, "all_ok": all(r.ok for r in results)},
        "results": [
            {
                "task": r.task_id,
                "status": r.status,
                "detail": r.detail,
                "duration_s": round(r.duration_s, 2),
                "log": r.log_path,
            }
            for r in results
        ],
    }
    (report_dir / "report.json").write_text(
        json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    root = ET.Element("testsuites")
    suite = ET.SubElement(root, "testsuite", name="zhuye-flow", tests=str(len(results)))
    for r in results:
        tc = ET.SubElement(suite, "testcase", name=r.task_id, time=f"{r.duration_s:.2f}")
        if r.status in ("fail", "timeout", "infra_error"):
            ET.SubElement(tc, "failure", message=f"[{r.status}] {r.detail}")
        elif r.status in ("skip",):
            ET.SubElement(tc, "skipped", message=r.detail)
    ET.ElementTree(root).write(report_dir / "junit.xml", encoding="utf-8", xml_declaration=True)


def main() -> int:
    parser = argparse.ArgumentParser(prog="runner.py")
    sub = parser.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list", help="列出任务与选集")
    run_p = sub.add_parser("run", help="执行选集或单任务")
    grp = run_p.add_mutually_exclusive_group(required=True)
    grp.add_argument("--suite")
    grp.add_argument("--task")
    grp.add_argument("--case")
    run_p.add_argument("--report-dir", default=str(ROOT / ".test-runner"))
    run_p.add_argument("--timeout", type=int, default=1800)
    run_p.add_argument("--dry-run", action="store_true")

    args = parser.parse_args()
    validate_registry()

    if args.cmd == "list":
        for tid, task in reg.TASKS.items():
            print(f"{tid:<28} [{task.get('coverage', 'mapped')}] {task.get('note', '')}")
        return 0

    if args.task:
        task_ids = [args.task]
    elif args.case:
        task_ids = [reg.CASE_INDEX[args.case]]
    else:
        task_ids = list(reg.SUITES[args.suite])

    if "shared.harness" not in task_ids:
        task_ids.insert(0, "shared.harness")

    results: list[TaskResult] = []
    for tid in task_ids:
        print(f"▶ {tid} ...", flush=True)
        res = run_task(tid, args)
        results.append(res)
        print(f"  → {res.status}: {res.detail}", flush=True)
        if res.status == "infra_error":
            break

    write_reports(Path(args.report_dir), results, " ".join(sys.argv[2:]))
    if any(r.status in ("fail", "timeout") for r in results):
        return 1
    if any(r.status in ("infra_error", "pending") for r in results):
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
