"""S5 跨节点返工环 + 人工审批驳回/放行 + Finally；S6 外部 CLI Harness + flow-gate-mcp。"""

from __future__ import annotations

from lib.client import pretty
from lib.context import E2EContext


def scenario_s5_rework_approval_reject_and_finally(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]

    ctx.reset_fake_llm(
        [
            {
                "id": "impl-rule",
                "match_contains": ["REWORK_IMPL_TOKEN"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_impl_write",
                                "name": "write",
                                "arguments": {
                                    "path": "CHANGELOG.md",
                                    "content": "## v1.0.0\n- fixed\n",
                                },
                            }
                        ]
                    },
                    {"text": "REWORK_IMPL_DONE: changelog created."},
                ],
            },
            {
                "id": "review-first-rework",
                "priority": 20,
                "max_executions": 1,
                "match_contains": ["REWORK_REVIEW_TOKEN"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_rev_rework",
                                "name": "submit_gate_result",
                                "arguments": {
                                    "decision": "rework",
                                    "reason": "FEEDBACK_FROM_FAKE_REVIEW: Please double-check changelog format",
                                },
                            }
                        ]
                    },
                    {"text": "Requested rework cleanly."},
                ],
            },
            {
                "id": "review-second-pass",
                "priority": 10,
                "match_contains": ["REWORK_REVIEW_TOKEN"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_rev_pass",
                                "name": "submit_gate_result",
                                "arguments": {
                                    "decision": "pass",
                                    "reason": "Review approved after rework",
                                },
                            }
                        ]
                    },
                    {"text": "Review passed cleanly."},
                ],
            },
        ]
    )

    wf_toml = f'''
schema_version = "v1"
key = "e2e-rework-approve-{ctx.sfx}"
name = "E2E 返工环 + 人工审批 + Finally"

[[nodes]]
id = "implement"
title = "开发实现"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "REWORK_IMPL_TOKEN: 请维护 CHANGELOG.md。"

[nodes.policy]
max_reworks = 4

[[nodes]]
id = "review"
title = "审校返工检验"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "REWORK_REVIEW_TOKEN: 核查变更日志并提交门禁。"

[nodes.policy]
reject_to = "implement"
max_reworks = 4

[[nodes]]
id = "release_gate"
title = "发布审批关口"
kind = "approval"
prompt = "是否允许发布本次返工修复版本？"
reject_to = "implement"

[[finally_nodes]]
id = "cleanup_mark"
title = "清理并生成收尾标记"
kind = "task"
executor = "shell"
config = {{ command = "echo 'FINALLY_EXECUTED_OK' > finally_marker.txt" }}

[[finally_nodes.artifact_outputs]]
name = "finally_marker"
path = "finally_marker.txt"
required = true
'''
    _, run = ctx.create_and_run_workflow(wf_toml, jwt)
    run_id = run["id"]

    ctx.poll_run_status(run_id, jwt, ("waiting_approval",), timeout_secs=60.0)
    reqs_phase1 = ctx.get_fake_requests()
    assert any(
        "FEEDBACK_FROM_FAKE_REVIEW" in r["last_user_text"] for r in reqs_phase1
    ), f"打回返工意见未注入上游 implement Prompt: {pretty(reqs_phase1)}"

    ctx.api.json(
        "POST",
        f"/api/v1/runs/{run_id}/reject",
        {"feedback": "HUMAN_REJECT_NOTE_55: add verification note", "reject_to": "implement"},
        token=jwt,
    )
    ctx.poll_run_status(run_id, jwt, ("waiting_approval",), timeout_secs=60.0)

    reqs_phase2 = ctx.get_fake_requests()
    assert any(
        "HUMAN_REJECT_NOTE_55" in r["last_user_text"] for r in reqs_phase2
    ), "人工审批驳回意见未注入返工节点"

    approvals = ctx.api.json("GET", "/api/v1/approvals?only_pending=true", token=jwt)
    pending_for_run = [a for a in approvals.get("items", []) if a.get("run_id") == run_id]
    assert len(pending_for_run) == 1, approvals
    app_row = pending_for_run[0]
    ctx.api.json(
        "POST",
        f"/api/v1/approvals/{app_row['id']}/decide",
        {"decision": "approve", "feedback": "LGTM", "lock_version": app_row["lock_version"]},
        token=jwt,
    )

    final_detail = ctx.poll_run_status(run_id, jwt, ("succeeded",), timeout_secs=45.0)
    assert final_detail["run"]["status"] == "succeeded"

    marker_arts = [
        a for a in final_detail.get("artifacts", []) if a.get("name") == "finally_marker"
    ]
    assert len(marker_arts) >= 1, final_detail
    _, marker_bytes, _ = ctx.api.raw(
        "GET", f"/api/v1/artifacts/{marker_arts[-1]['id']}/download", token=jwt
    )
    assert b"FINALLY_EXECUTED_OK" in marker_bytes, marker_bytes


def scenario_s6_external_cli_harness_and_gate_mcp(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]

    ctx.reset_fake_llm(
        [
            {
                "id": "ext-cli-rule",
                "match_contains": ["EXT_CLI_MARKER_321"],
                "steps": [{"text": "EXT_CLI_FAKE_LLM_ACK"}],
            }
        ]
    )

    wf_toml = f'''
schema_version = "v1"
key = "e2e-external-cli-{ctx.sfx}"
name = "E2E 外部 CLI + flow-gate-mcp 闭环"

[[nodes]]
id = "ext_agent"
title = "Claude Code 外部执行器节点"
kind = "agent"
harness = "claude-code"
model = "fake-claude"
node_prompt = "请执行 EXT_CLI_MARKER_321 外部代理校验。"

[[nodes.artifact_outputs]]
name = "ext_out"
path = "external_cli_output.txt"
required = true
'''
    _, run = ctx.create_and_run_workflow(wf_toml, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=45.0)
    assert detail["run"]["status"] == "succeeded"

    reqs = ctx.get_fake_requests()
    assert any(
        r["endpoint"] == "anthropic" and "EXT_CLI_MARKER_321" in r["last_user_text"]
        for r in reqs
    ), f"外部 CLI 未经 FAKE_LLM_URL 命中 Fake Anthropic 端点: {reqs}"

    ext_arts = [a for a in detail.get("artifacts", []) if a.get("name") == "ext_out"]
    assert len(ext_arts) >= 1, detail
    _, ext_bytes, _ = ctx.api.raw(
        "GET", f"/api/v1/artifacts/{ext_arts[0]['id']}/download", token=jwt
    )
    assert b"EXT_CLI_FAKE_LLM_ACK" in ext_bytes, ext_bytes
