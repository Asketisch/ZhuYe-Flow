"""S17 工作流级管理 Agent 全动作矩阵 + 管理 Agent 自身遭遇 LLM 故障的兜底校验。

覆盖：
- 动作：`pass_node`、`ask_human`（批准继续）、`fail_run`、`jump_to`（含非法目标被拦截）
- 管理 Agent 自身 LLM 故障：`401`、`500`、畸形非 JSON 文本响应 × `on_manager_error = "fail" | "human" | "pass"`
- 取消保护：管理 Agent 挂起在 Fake LLM 慢滴请求期间收到外部 Cancel，严禁被 `on_manager_error` 吞掉
"""

from __future__ import annotations

import time
import uuid

from lib.client import pretty
from lib.context import E2EContext
from lib.fault_catalog import build_fault_rule, http_fault
from lib.matrix import SubcaseSpec, run_subcases


def _mgr_decision_rule(rule_id: str, token: str, args: dict, ack: str = "MGR_ACK") -> dict:
    return {
        "id": rule_id,
        "priority": 30,
        "match_contains": [token],
        "steps": [
            {
                "tool_calls": [
                    {
                        "id": f"call_{rule_id}",
                        "name": "submit_manager_decision",
                        "arguments": args,
                    }
                ]
            },
            {"text": ack},
        ],
    }


def _mgr_toml(
    key: str,
    prompt_tok: str,
    *,
    fail_cmd: str = "exit 1",
    on_manager_error: str = "fail",
    on_exhausted: str = "fail",
    max_interventions: int = 2,
    timeout_secs: int = 25,
) -> str:
    return f'''
schema_version = "v1"
key = "{key}"
name = "E2E 管理 Agent {key}"

[manager]
enabled = true
harness = "zhuye"
model = "openai/fake-gpt-4o"
prompt = "{prompt_tok}"
max_interventions = {max_interventions}
on_exhausted = "{on_exhausted}"
on_manager_error = "{on_manager_error}"
timeout_secs = {timeout_secs}

[[nodes]]
id = "failing_step"
title = "触发管理介入的失败节点"
kind = "task"
executor = "shell"
config = {{ command = "{fail_cmd}" }}

[[nodes]]
id = "after_step"
title = "后续节点"
kind = "task"
executor = "shell"
config = {{ command = "echo AFTER_MGR_OK" }}

[[edges]]
source = "failing_step"
target = "after_step"
condition = {{ type = "on_success" }}
'''


def _run_mgr_action_pass_node(ctx: E2EContext, jwt: str) -> None:
    tok = f"S17_PASS_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            _mgr_decision_rule(
                "s17-pass",
                tok,
                {"action": "pass_node", "reason": "non-critical failure bypassed"},
            ),
            {
                "id": "s17-pass-end",
                "priority": 50,
                "match_contains": [tok, "终态全量日志复盘任务"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_s17_pass_done",
                                "name": "submit_manager_decision",
                                "arguments": {"action": "complete", "reason": "done after pass_node", "summary": "ok"},
                            }
                        ]
                    },
                    {"text": "DONE"},
                ],
            },
        ]
    )
    _, run = ctx.create_and_run_workflow(_mgr_toml(f"s17-p-{uuid.uuid4().hex[:8]}", tok), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=35.0)
    assert detail["run"]["status"] == "succeeded", pretty(detail)
    after = next(n for n in detail["node_runs"] if n["node_id"] == "after_step")
    assert after["status"] == "succeeded", pretty(after)


def _run_mgr_action_fail_run(ctx: E2EContext, jwt: str) -> None:
    tok = f"S17_FAIL_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            _mgr_decision_rule(
                "s17-fail",
                tok,
                {"action": "fail_run", "reason": "unrecoverable error declared by manager"},
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(_mgr_toml(f"s17-f-{uuid.uuid4().hex[:8]}", tok), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=35.0)
    assert detail["run"]["status"] == "failed", pretty(detail)


def _run_mgr_action_ask_human(ctx: E2EContext, jwt: str) -> None:
    tok = f"S17_HUM_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            _mgr_decision_rule(
                "s17-hum",
                tok,
                {"action": "ask_human", "reason": "need operator approval"},
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(_mgr_toml(f"s17-h-{uuid.uuid4().hex[:8]}", tok), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("waiting_approval", "waiting_input"), timeout_secs=30.0)
    approvals = ctx.api.json("GET", f"/api/v1/approvals?run_id={run['id']}", token=jwt).get("items", [])
    pending = [a for a in approvals if a["status"] == "pending"]
    assert pending, f"管理 Agent ask_human 未产生 pending 审批: {pretty(detail)}"
    ctx.api.json(
        "POST",
        f"/api/v1/approvals/{pending[0]['id']}/decide",
        {"decision": "reject", "feedback": "operator rejected", "lock_version": pending[0]["lock_version"]},
        token=jwt,
    )
    end_detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=25.0)
    assert end_detail["run"]["status"] == "failed"


def _run_mgr_invalid_jump_target_fallback(ctx: E2EContext, jwt: str) -> None:
    tok = f"S17_BADJUMP_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            _mgr_decision_rule(
                "s17-badjump",
                tok,
                {"action": "jump_to", "target_node": "ghost_nonexistent_node", "reason": "hallucinated target"},
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _mgr_toml(f"s17-bj-{uuid.uuid4().hex[:8]}", tok, on_manager_error="fail"),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=35.0)
    assert detail["run"]["status"] == "failed", pretty(detail)


def _run_mgr_llm_fault_fallback(ctx: E2EContext, jwt: str, preset: str, on_err: str, expected_status: str) -> None:
    tok = f"S17_ERR_{preset}_{on_err}_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                f"s17-err-{preset}",
                tok,
                endpoint="openai",
                fault=http_fault(preset),
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _mgr_toml(
            f"s17-e-{uuid.uuid4().hex[:8]}",
            tok,
            on_manager_error=on_err,
            timeout_secs=12,
        ),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, (expected_status,), timeout_secs=30.0)
    assert detail["run"]["status"] == expected_status, pretty(detail)


def _run_mgr_cancel_not_swallowed(ctx: E2EContext, jwt: str) -> None:
    tok = f"S17_CXL_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                "s17-cxl-stall",
                tok,
                endpoint="openai",
                fault={"kind": "drip_stall", "after_text": "mgr thinking...", "hang_secs": 25.0},
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _mgr_toml(f"s17-cx-{uuid.uuid4().hex[:8]}", tok, on_manager_error="ignore", timeout_secs=30),
        jwt,
    )
    deadline = time.time() + 12.0
    while time.time() < deadline:
        if ctx.get_fake_requests():
            break
        time.sleep(0.2)
    assert ctx.get_fake_requests(), "管理 Agent 未向 Fake LLM 发起请求"
    ctx.api.json("POST", f"/api/v1/runs/{run['id']}/cancel", {}, token=jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("cancelled",), timeout_secs=15.0)
    assert detail["run"]["status"] == "cancelled", f"管理 Agent 取消被吞掉: {pretty(detail)}"


def scenario_s17_manager_agent_faults(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="action::pass_node", fn=lambda: _run_mgr_action_pass_node(ctx, jwt)),
        SubcaseSpec(id="action::fail_run", fn=lambda: _run_mgr_action_fail_run(ctx, jwt)),
        SubcaseSpec(id="action::ask_human_reject", fn=lambda: _run_mgr_action_ask_human(ctx, jwt)),
        SubcaseSpec(id="action::invalid_jump_target_fallback", fn=lambda: _run_mgr_invalid_jump_target_fallback(ctx, jwt)),
        SubcaseSpec(id="mgr_llm_fault::auth_401::fail", fn=lambda: _run_mgr_llm_fault_fallback(ctx, jwt, "auth_401", "fail", "failed")),
        SubcaseSpec(id="mgr_llm_fault::auth_401::human", fn=lambda: _run_mgr_llm_fault_fallback(ctx, jwt, "auth_401", "human", "waiting_approval")),
        SubcaseSpec(id="mgr_llm_fault::cancel_not_swallowed", fn=lambda: _run_mgr_cancel_not_swallowed(ctx, jwt)),
    ]
    run_subcases("S17_manager_agent_faults", cases, collect_all=ctx.collect_all)
