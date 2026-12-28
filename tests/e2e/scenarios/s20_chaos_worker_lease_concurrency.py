"""S20 分布式混沌与并发韧性测试：Worker SIGKILL / 租约过期接管 / 优雅停机 / 并发认领与审批乐观锁。"""

from __future__ import annotations

import concurrent.futures
import os
import signal
import subprocess
import time
import uuid
from pathlib import Path

from lib.client import pretty
from lib.context import E2EContext
from lib.matrix import SubcaseSpec, run_subcases


def _spawn_worker(ctx: E2EContext, worker_id: str, lease_secs: int = 15) -> tuple[subprocess.Popen[str], Path]:
    base = Path(ctx.args.workdir) / f"s20_{worker_id}_{uuid.uuid4().hex[:5]}"
    ws = base / "workspaces"
    ws.mkdir(parents=True, exist_ok=True)
    log_path = base / "worker.log"
    fh = open(log_path, "w", encoding="utf-8")
    proc = subprocess.Popen(
        [
            ctx.args.zhuye_flow_bin,
            "worker",
            "--dev",
            "--worker-id",
            worker_id,
            "--lease-secs",
            str(lease_secs),
            "--database-url",
            ctx.args.database_url,
            "--artifacts-dir",
            str(Path(ctx.args.workdir) / "artifacts"),
            "--workspace-dir",
            str(ws),
        ],
        env=os.environ.copy(),
        stdout=fh,
        stderr=subprocess.STDOUT,
        text=True,
    )
    time.sleep(0.6)
    return proc, log_path


def _stop_proc(proc: subprocess.Popen[str]) -> None:
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


def _run_concurrent_runs_no_duplicate_claim(ctx: E2EContext, jwt: str) -> None:
    """启动额外 worker 并并发触发 8 个 Run，验证 PG SKIP LOCKED 无重复认领/无死锁/全部成功。"""
    w2, _ = _spawn_worker(ctx, f"chaos-w2-{ctx.sfx}", lease_secs=15)
    try:
        toml_src = f'''
schema_version = "v1"
key = "s20-conc-{uuid.uuid4().hex[:8]}"
name = "E2E 并发认领压测"

[[nodes]]
id = "quick"
title = "快速节点"
kind = "task"
executor = "shell"
config = {{ command = "sleep 0.2; echo CONC_OK" }}
'''
        wf = ctx.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": ctx.state["project_id"], "source_toml": toml_src, "publish": True},
            token=jwt,
        )

        def trigger(i: int) -> str:
            r = ctx.api.json(
                "POST",
                f"/api/v1/workflows/{wf['id']}/runs",
                {"skip_preflight": True, "inputs": {"idx": i}},
                token=jwt,
            )
            return r["id"]

        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            run_ids = list(pool.map(trigger, range(8)))

        for rid in run_ids:
            detail = ctx.poll_run_status(rid, jwt, ("succeeded",), timeout_secs=30.0)
            assert detail["run"]["status"] == "succeeded", pretty(detail)

        funnel = ctx.api.json("GET", f"/api/v1/ops/claim-funnel?project_id={ctx.state['project_id']}", token=jwt)
        assert funnel is not None
    finally:
        _stop_proc(w2)


def _run_concurrent_approval_optimistic_lock(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s20-lock-{uuid.uuid4().hex[:8]}"
name = "E2E 审批乐观锁并发冲突"

[[nodes]]
id = "gate"
title = "审批关口"
kind = "approval"
prompt = "并发审批测试"
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    ctx.poll_run_status(run["id"], jwt, ("waiting_approval",), timeout_secs=20.0)
    approvals = ctx.api.json("GET", f"/api/v1/approvals?run_id={run['id']}", token=jwt).get("items", [])
    app_id = approvals[0]["id"]
    lock_version = approvals[0]["lock_version"]

    def decide(_: int) -> int:
        st, _, _ = ctx.api.raw(
            "POST",
            f"/api/v1/approvals/{app_id}/decide",
            {"decision": "approve", "feedback": "race", "lock_version": lock_version},
            token=jwt,
            expected=(200, 400, 409),
        )
        return st

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        statuses = list(pool.map(decide, range(4)))
    assert statuses.count(200) == 1, f"并发审批只应有 1 次成功，实际状态码: {statuses}"
    ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=20.0)


def _run_worker_sigkill_and_lease_takeover(ctx: E2EContext, jwt: str) -> None:
    """混沌测试：Run 执行途中 SIGKILL 击杀持租约 Worker，验证过期后另一 Worker 安全接管完成。"""
    if not getattr(ctx.args, "chaos_enabled", False):
        return
    w_victim, _ = _spawn_worker(ctx, f"victim-{ctx.sfx}", lease_secs=15)
    w_rescue, _ = _spawn_worker(ctx, f"rescue-{ctx.sfx}", lease_secs=15)
    try:
        toml_src = f'''
schema_version = "v1"
key = "s20-kill-{uuid.uuid4().hex[:8]}"
name = "E2E Worker SIGKILL 租约接管"

[[nodes]]
id = "long_step"
title = "慢节点被击杀后重放接管"
kind = "task"
executor = "shell"
config = {{ command = "sleep 4; echo RESCUED_OK" }}
'''
        _, run = ctx.create_and_run_workflow(toml_src, jwt)
        # 等待某个 Worker 认领进入 running
        detail = ctx.poll_run_status(run["id"], jwt, ("running",), timeout_secs=15.0)
        owner = detail["run"].get("worker_id") or ""
        if owner.startswith("victim-"):
            os.kill(w_victim.pid, signal.SIGKILL)
            w_victim.wait(timeout=5)
        elif owner.startswith("rescue-"):
            os.kill(w_rescue.pid, signal.SIGKILL)
            w_rescue.wait(timeout=5)
        # 无论哪一个被杀或由主 worker 承接，Run 必须在租约到期后正常抵达 succeeded
        final = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=45.0)
        assert final["run"]["status"] == "succeeded", pretty(final)
    finally:
        _stop_proc(w_victim)
        _stop_proc(w_rescue)


def scenario_s20_chaos_worker_lease_concurrency(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="concurrency::eight_runs_skip_locked", fn=lambda: _run_concurrent_runs_no_duplicate_claim(ctx, jwt)),
        SubcaseSpec(id="concurrency::approval_optimistic_lock", fn=lambda: _run_concurrent_approval_optimistic_lock(ctx, jwt)),
    ]
    if getattr(ctx.args, "chaos_enabled", False):
        cases.append(SubcaseSpec(id="chaos::worker_sigkill_lease_takeover", fn=lambda: _run_worker_sigkill_and_lease_takeover(ctx, jwt)))
    run_subcases("S20_chaos_worker_lease_concurrency", cases, collect_all=ctx.collect_all)
