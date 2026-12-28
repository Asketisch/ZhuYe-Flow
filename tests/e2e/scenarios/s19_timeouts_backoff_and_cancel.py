"""S19 退避策略、Retry-After、custom non_retryable_errors、硬超时、退避期 Cancel 与自纠错耗尽。"""

from __future__ import annotations

import time
import uuid

from lib.client import pretty
from lib.context import E2EContext
from lib.matrix import SubcaseSpec, run_subcases


def _run_shell_retry_backoff_and_recover(ctx: E2EContext, jwt: str) -> None:
    marker = f"/tmp/zhuye_e2e_s19_{uuid.uuid4().hex[:8]}.cnt"
    toml_src = f'''
schema_version = "v1"
key = "s19-retry-{uuid.uuid4().hex[:8]}"
name = "E2E 指数退避重试恢复"

[[nodes]]
id = "flaky_sh"
title = "前两次失败第三次成功"
kind = "task"
executor = "shell"
config = {{ command = "n=$(cat {marker} 2>/dev/null || echo 0); n=$((n+1)); echo $n > {marker}; if [ $n -lt 3 ]; then echo 'transient 502' >&2; exit 1; fi; echo RETRY_OK_$n" }}

[nodes.policy]
max_retries = 3
retry_initial_secs = 0.2
retry_max_secs = 1.0
backoff_coeff = 2.0
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=25.0)
    assert detail["run"]["status"] == "succeeded", pretty(detail)
    events = ctx.list_run_events(run["id"], jwt)
    retries = [e for e in events if e.get("event_type") == "node.retrying"]
    assert len(retries) == 2, f"期望精确重试 2 次，实际 {len(retries)}: {pretty(retries)}"


def _run_custom_non_retryable_stops_immediately(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s19-nr-{uuid.uuid4().hex[:8]}"
name = "E2E 自定义不可重试错误"

[[nodes]]
id = "nr_sh"
title = "命中 non_retryable_errors 立即停止"
kind = "task"
executor = "shell"
config = {{ command = "echo 'FATAL_SCHEMA_VIOLATION_XYZ' >&2; exit 1" }}

[nodes.policy]
max_retries = 4
retry_initial_secs = 1.0
non_retryable_errors = ["fatal_schema_violation_xyz"]
'''
    t0 = time.monotonic()
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=15.0)
    elapsed = time.monotonic() - t0
    events = ctx.list_run_events(run["id"], jwt)
    assert not [e for e in events if e.get("event_type") == "node.retrying"], pretty(events)
    assert elapsed < 6.0, f"未立即中止，耗时 {elapsed:.2f}s"
    assert detail["run"]["status"] == "failed"


def _run_cancel_during_retry_backoff(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s19-cxl-bk-{uuid.uuid4().hex[:8]}"
name = "E2E 退避等待期间取消"

[[nodes]]
id = "slow_bk"
title = "失败后长退避"
kind = "task"
executor = "shell"
config = {{ command = "echo 'temp error' >&2; exit 1" }}

[nodes.policy]
max_retries = 3
retry_initial_secs = 20.0
retry_max_secs = 30.0
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    # 等待进入第一次 node.retrying 后立刻取消
    deadline = time.time() + 12.0
    saw_retry = False
    while time.time() < deadline:
        evs = ctx.list_run_events(run["id"], jwt)
        if any(e.get("event_type") == "node.retrying" for e in evs):
            saw_retry = True
            break
        time.sleep(0.2)
    assert saw_retry, "未观察到 node.retrying 进入退避等待"
    t0 = time.monotonic()
    ctx.api.json("POST", f"/api/v1/runs/{run['id']}/cancel", {}, token=jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("cancelled",), timeout_secs=10.0)
    assert time.monotonic() - t0 < 5.0, "退避期间取消响应过慢"
    assert detail["run"]["status"] == "cancelled"


def _run_wall_timeout(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s19-wall-{uuid.uuid4().hex[:8]}"
name = "E2E 硬超时"

[[nodes]]
id = "hang_sh"
title = "超过 timeout_secs"
kind = "task"
executor = "shell"
config = {{ command = "sleep 20" }}

[nodes.policy]
timeout_secs = 2
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=15.0)
    nr = next(n for n in detail["node_runs"] if n["node_id"] == "hang_sh")
    assert nr.get("failure_reason") == "wall_timeout", pretty(nr)


def _run_self_loop_exhausted_human(ctx: E2EContext, jwt: str) -> None:
    tok = f"S19_SLH_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            {
                "id": "s19-slh",
                "match_contains": [tok],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_slh",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "self loop attempt"},
                            }
                        ]
                    },
                    {"text": "SELF_LOOP_DONE"},
                ],
            }
        ]
    )
    toml_src = f'''
schema_version = "v1"
key = "s19-slh-{uuid.uuid4().hex[:8]}"
name = "E2E 自纠错耗尽转人工"

[[nodes]]
id = "sl_node"
title = "验证门禁持续失败转人工"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "执行 {tok}。"

[nodes.self_loop]
enabled = true
max_iterations = 2
on_exhausted = "human"

[[nodes.verification]]
name = "always_fail_gate"
commands = ["exit 1"]
required = true
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("waiting_approval",), timeout_secs=35.0)
    assert detail["run"]["status"] == "waiting_approval", pretty(detail)


def scenario_s19_timeouts_backoff_and_cancel(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="retry::exponential_backoff_recover", fn=lambda: _run_shell_retry_backoff_and_recover(ctx, jwt)),
        SubcaseSpec(id="retry::custom_non_retryable_fast_fail", fn=lambda: _run_custom_non_retryable_stops_immediately(ctx, jwt)),
        SubcaseSpec(id="retry::cancel_during_backoff", fn=lambda: _run_cancel_during_retry_backoff(ctx, jwt)),
        SubcaseSpec(id="timeout::wall_timeout_reason", fn=lambda: _run_wall_timeout(ctx, jwt)),
        SubcaseSpec(id="self_loop::exhausted_escalates_human", fn=lambda: _run_self_loop_exhausted_human(ctx, jwt)),
    ]
    run_subcases("S19_timeouts_backoff_and_cancel", cases, collect_all=ctx.collect_all)
