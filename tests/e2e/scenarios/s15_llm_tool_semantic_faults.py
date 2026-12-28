"""S15 LLM 工具调用与语义层畸变测试（非法 JSON 参数、缺失必填、未知工具、重复 call_id、SSTI、缺门禁、循环守卫）。"""

from __future__ import annotations

import uuid

from lib.client import pretty
from lib.context import E2EContext
from lib.matrix import SubcaseSpec, run_subcases


def _agent_toml(key: str, prompt_token: str, *, model: str = "openai/fake-gpt-4o", verification: str = "") -> str:
    return f'''
schema_version = "v1"
key = "{key}"
name = "E2E 语义故障 {key}"

[[nodes]]
id = "sem_node"
title = "语义异常探测节点"
kind = "agent"
harness = "zhuye"
model = "{model}"
node_prompt = "执行 {prompt_token} 语义探测。"
{verification}
'''


def _run_corrupt_tool_self_heal(ctx: E2EContext, jwt: str, mode: str) -> None:
    tok = f"S15_CT_{mode}_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            {
                "id": f"s15-{mode}",
                "match_contains": [tok],
                "steps": [
                    {"corrupt_tool_call": mode},
                    {
                        "tool_calls": [
                            {
                                "id": f"call_heal_{mode}",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": f"healed after {mode}"},
                            }
                        ]
                    },
                    {"text": f"HEALED_{mode}"},
                ],
            }
        ]
    )
    _, run = ctx.create_and_run_workflow(_agent_toml(f"s15-{uuid.uuid4().hex[:8]}", tok), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=35.0)
    assert detail["run"]["status"] == "succeeded", pretty(detail)

    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 2, f"{mode}: 期望模型收到错误回传并在第 2 轮自愈，实际请求 {len(reqs)}"
    if mode in ("invalid_json_args", "unknown_tool", "missing_required_arg"):
        assert reqs[1]["latest_tool_result"], f"{mode}: 第 2 轮请求缺少错误工具回执: {reqs[1]}"


def _run_plain_text_no_gate(ctx: E2EContext, jwt: str) -> None:
    tok = f"S15_NOGATE_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            {
                "id": "s15-nogate",
                "match_contains": [tok],
                "steps": [{"text": "PLAIN_TEXT_WITHOUT_GATE_CALL"}],
            }
        ]
    )
    _, run = ctx.create_and_run_workflow(_agent_toml(f"s15-ng-{uuid.uuid4().hex[:8]}", tok), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=30.0)
    nr = next(n for n in detail["node_runs"] if n["node_id"] == "sem_node")
    assert "PLAIN_TEXT_WITHOUT_GATE_CALL" in str((nr.get("outputs") or {}).get("final_output") or "")


def _run_ssti_template_in_output(ctx: E2EContext, jwt: str) -> None:
    tok = f"S15_SSTI_{uuid.uuid4().hex[:6]}"
    ssti_payload = "{{ 7 * 7 }} {{ undefined_secret_var }} {% for x in range(3) %}x{% endfor %}"
    ctx.reset_fake_llm(
        [
            {
                "id": "s15-ssti",
                "match_contains": [tok],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_ssti",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": ssti_payload, "summary": ssti_payload},
                            }
                        ]
                    },
                    {"text": ssti_payload},
                ],
            }
        ]
    )
    wf_toml = f'''
schema_version = "v1"
key = "s15-ssti-{uuid.uuid4().hex[:8]}"
name = "E2E SSTI 防二次渲染"

[[nodes]]
id = "sem_node"
title = "产生模板字面量的节点"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "执行 {tok}。"

[[nodes]]
id = "downstream"
title = "消费上游含双花括号文本的节点"
kind = "task"
executor = "shell"
config = {{ command = "echo DOWNSTREAM_OK" }}

[[edges]]
source = "sem_node"
target = "downstream"
condition = {{ type = "on_success" }}
'''
    _, run = ctx.create_and_run_workflow(wf_toml, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=35.0)
    nr = next(n for n in detail["node_runs"] if n["node_id"] == "sem_node")
    final_out = str((nr.get("outputs") or {}).get("final_output") or "")
    # 不得被求值成 "49"
    assert "{{ 7 * 7 }}" in final_out, f"疑似发生模板二次渲染: {final_out!r}"


def _run_invalid_gate_decision_enum(ctx: E2EContext, jwt: str) -> None:
    tok = f"S15_BADENUM_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            {
                "id": "s15-badenum",
                "match_contains": [tok],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_badenum",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "definitely_invalid_enum", "reason": "bad"},
                            }
                        ]
                    },
                    {
                        "tool_calls": [
                            {
                                "id": "call_goodenum",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "corrected enum"},
                            }
                        ]
                    },
                    {"text": "ENUM_CORRECTED"},
                ],
            }
        ]
    )
    _, run = ctx.create_and_run_workflow(_agent_toml(f"s15-en-{uuid.uuid4().hex[:8]}", tok), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded", "failed"), timeout_secs=35.0)
    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 2, f"非法 gate decision 应回传错误或拒绝，实际请求 {len(reqs)}"
    assert detail["run"]["status"] == "succeeded", pretty(detail)


def _run_parallel_mixed_tools(ctx: E2EContext, jwt: str) -> None:
    tok = f"S15_MIXED_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            {
                "id": "s15-mixed",
                "match_contains": [tok],
                "steps": [
                    {
                        "tool_calls": [
                            {"id": "call_good_var", "name": "workflow_get_var", "arguments": {"key": "demo_key"}},
                            {"id": "call_bad_ghost", "name": "nonexistent_parallel_tool", "arguments": {}},
                        ]
                    },
                    {
                        "tool_calls": [
                            {
                                "id": "call_done_mixed",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "parallel mixed recovered"},
                            }
                        ]
                    },
                    {"text": "PARALLEL_MIXED_OK"},
                ],
            }
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _agent_toml(f"s15-mx-{uuid.uuid4().hex[:8]}", tok),
        jwt,
        inputs={"demo_key": "HELLO_VAR_42"},
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=35.0)
    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 2
    assert "HELLO_VAR_42" in reqs[1]["latest_tool_result"], reqs[1]
    assert detail["run"]["status"] == "succeeded"


def scenario_s15_llm_tool_semantic_faults(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="corrupt::invalid_json_args", fn=lambda: _run_corrupt_tool_self_heal(ctx, jwt, "invalid_json_args")),
        SubcaseSpec(id="corrupt::missing_required_arg", fn=lambda: _run_corrupt_tool_self_heal(ctx, jwt, "missing_required_arg")),
        SubcaseSpec(id="corrupt::unknown_tool", fn=lambda: _run_corrupt_tool_self_heal(ctx, jwt, "unknown_tool")),
        SubcaseSpec(id="corrupt::duplicate_call_ids", fn=lambda: _run_corrupt_tool_self_heal(ctx, jwt, "conflicting_duplicate_ids")),
        SubcaseSpec(id="semantic::plain_text_no_gate", fn=lambda: _run_plain_text_no_gate(ctx, jwt)),
        SubcaseSpec(id="semantic::ssti_no_double_render", fn=lambda: _run_ssti_template_in_output(ctx, jwt)),
        SubcaseSpec(id="semantic::invalid_gate_enum_heals", fn=lambda: _run_invalid_gate_decision_enum(ctx, jwt)),
        SubcaseSpec(id="semantic::parallel_mixed_good_and_bad_tool", fn=lambda: _run_parallel_mixed_tools(ctx, jwt)),
    ]
    run_subcases("S15_llm_tool_semantic_faults", cases, collect_all=ctx.collect_all)
