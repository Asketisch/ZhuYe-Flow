"""S11 工作流级管理 Agent + 双态缓冲汇报日志（真实 ZhuYeNativeHarness -> Fake LLM -> 工具闭环）。"""

from __future__ import annotations

import json

from lib.client import pretty
from lib.context import E2EContext


def _manager_decision_rule(
    rule_id: str,
    match_contains: list[str],
    arguments: dict,
    final_text: str,
    priority: int = 10,
    max_executions: int | None = None,
) -> dict:
    rule: dict = {
        "id": rule_id,
        "priority": priority,
        "match_contains": match_contains,
        "steps": [
            {
                "tool_calls": [
                    {
                        "id": f"call_{rule_id}",
                        "name": "submit_manager_decision",
                        "arguments": arguments,
                    }
                ]
            },
            {"text": final_text},
        ],
    }
    if max_executions is not None:
        rule["max_executions"] = max_executions
    return rule


def scenario_s11_manager_agent_buffered_reports(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]

    # 1. 正常路径零激活 + 终态全量汇报（3 正常节点仅在 WorkflowCompleted 时激活 1 次管理 Agent）
    ctx.reset_fake_llm(
        [
            _manager_decision_rule(
                "mgr-ok-complete",
                ["MGR_OK_ONLY_TOKEN", "终态全量日志复盘任务"],
                {
                    "action": "complete",
                    "reason": "全部节点正常运行，无故障介入",
                    "summary": "### 终态汇总\n3 个正常节点均已缓存并复盘通过。",
                    "next_steps": ["持续观察监控"],
                },
                "MGR_OK_COMPLETE_ACK",
            )
        ]
    )
    ok_toml = f'''
schema_version = "v1"
key = "e2e-mgr-ok-{ctx.sfx}"
name = "E2E 管理 Agent 正常缓冲流"

[manager]
enabled = true
harness = "zhuye"
model = "openai/fake-gpt-4o"
prompt = "MGR_OK_ONLY_TOKEN"
max_interventions = 2

[[nodes]]
id = "n1"
title = "步骤 1"
kind = "task"
executor = "shell"
config = {{ command = "echo STEP_1_LOG_OK" }}

[[nodes]]
id = "n2"
title = "步骤 2"
kind = "task"
executor = "shell"
config = {{ command = "echo STEP_2_LOG_OK" }}

[[nodes]]
id = "n3"
title = "步骤 3"
kind = "task"
executor = "shell"
config = {{ command = "echo STEP_3_LOG_OK" }}
'''
    _, ok_run = ctx.create_and_run_workflow(ok_toml, jwt)
    ctx.poll_run_status(ok_run["id"], jwt, ("succeeded",), timeout_secs=60.0)

    ok_reqs = ctx.get_fake_requests()
    assert len(ok_reqs) >= 1, f"终态未激活管理 Agent: {ok_reqs}"
    assert all("故障处置任务" not in r["last_user_text"] for r in ok_reqs), pretty(ok_reqs)
    first_mgr_prompt = ok_reqs[0]["last_user_text"]
    assert "终态全量日志复盘任务" in first_mgr_prompt
    assert "submit_manager_decision" in ok_reqs[0]["tool_names"]
    for step_id in ("n1", "n2", "n3"):
        assert step_id in first_mgr_prompt, f"终态 Prompt 缺少缓存节点 {step_id}"

    ok_overview = ctx.api.json("GET", f"/api/v1/runs/{ok_run['id']}/manager", token=jwt)
    assert ok_overview["has_cache_file"] is True, ok_overview
    assert ok_overview["summary"]["failure_interventions"] == 0, ok_overview
    assert ok_overview["summary"]["total_interventions"] == 1, ok_overview
    assert ok_overview["summary"]["ok_reports"] == 3, ok_overview
    assert ok_overview["summary"]["failed_reports"] == 0, ok_overview

    _, jsonl_bytes, _ = ctx.api.raw(
        "GET", f"/api/v1/runs/{ok_run['id']}/manager/report-cache", token=jwt
    )
    jsonl_lines = [ln for ln in jsonl_bytes.decode("utf-8").splitlines() if ln.strip()]
    assert len(jsonl_lines) == 3, jsonl_lines
    parsed_entries = [json.loads(ln) for ln in jsonl_lines]
    assert all(e["status"] == "ok" for e in parsed_entries), parsed_entries

    # 2. 静态 OnFailure 补偿边优先于管理 Agent（失败阶段零唤醒，缓存标记 handled_by=on_failure_edge）
    ctx.reset_fake_llm(
        [
            _manager_decision_rule(
                "mgr-onfail-complete",
                ["MGR_ONFAIL_TOKEN", "终态全量日志复盘任务"],
                {"action": "complete", "reason": "静态 OnFailure 边已完成补偿"},
                "MGR_ONFAIL_DONE",
            )
        ]
    )
    of_toml = f'''
schema_version = "v1"
key = "e2e-mgr-onfailure-{ctx.sfx}"
name = "E2E 管理 Agent 静态 OnFailure 优先流"

[manager]
enabled = true
harness = "zhuye"
model = "openai/fake-gpt-4o"
prompt = "MGR_ONFAIL_TOKEN"
max_interventions = 2

[[nodes]]
id = "boom"
title = "会失败的主节点"
kind = "task"
executor = "shell"
config = {{ command = "exit 1" }}

[[nodes]]
id = "recover"
title = "静态补偿节点"
kind = "task"
executor = "shell"
config = {{ command = "echo RECOVERED_STATIC" }}

[[edges]]
source = "boom"
target = "recover"
condition = {{ type = "on_failure" }}
'''
    _, of_run = ctx.create_and_run_workflow(of_toml, jwt)
    ctx.poll_run_status(of_run["id"], jwt, ("succeeded",), timeout_secs=60.0)

    of_reqs = ctx.get_fake_requests()
    assert all("故障处置任务" not in r["last_user_text"] for r in of_reqs), pretty(of_reqs)
    of_overview = ctx.api.json("GET", f"/api/v1/runs/{of_run['id']}/manager", token=jwt)
    assert of_overview["summary"]["failure_interventions"] == 0, of_overview
    assert of_overview["summary"]["total_interventions"] == 1, of_overview
    boom_report = next(r for r in of_overview["reports"] if r["node_id"] == "boom")
    assert boom_report["status"] == "failed", boom_report
    assert boom_report.get("handled_by") == "on_failure_edge", boom_report

    # 3. 故障即时激活 -> retry_node 自愈 + 终态 trigger_workflow 串联下游工作流
    downstream_key = f"e2e-mgr-downstream-{ctx.sfx}"
    downstream_toml = f'''
schema_version = "v1"
key = "{downstream_key}"
name = "E2E 管理 Agent 下游触发流"

[[nodes]]
id = "d1"
title = "下游执行"
kind = "task"
executor = "shell"
config = {{ command = "echo DOWNSTREAM_OK" }}
'''
    ctx.api.json(
        "POST",
        "/api/v1/workflows",
        {"project_id": ctx.state["project_id"], "source_toml": downstream_toml, "publish": True},
        token=jwt,
    )

    ctx.reset_fake_llm(
        [
            _manager_decision_rule(
                "mgr-heal-retry",
                ["MGR_HEAL_TOKEN", "故障处置任务"],
                {
                    "action": "retry_node",
                    "target_node_id": "flaky",
                    "guidance": "apply-fix",
                    "reason": "检测到瞬时故障，注入修复指引重试",
                },
                "MGR_RETRY_ACK",
                priority=20,
                max_executions=1,
            ),
            _manager_decision_rule(
                "mgr-heal-trigger",
                ["MGR_HEAL_TOKEN", "终态全量日志复盘任务"],
                {
                    "action": "trigger_workflow",
                    "next_workflow_key": downstream_key,
                    "reason": "自愈完成后自动串联下游工作流",
                    "summary": "自愈成功并触发下游",
                },
                "MGR_TRIGGER_ACK",
                priority=10,
            ),
        ]
    )
    heal_toml = f'''
schema_version = "v1"
key = "e2e-mgr-heal-{ctx.sfx}"
name = "E2E 管理 Agent 故障自愈串联流"

[manager]
enabled = true
harness = "zhuye"
model = "openai/fake-gpt-4o"
prompt = "MGR_HEAL_TOKEN"
max_interventions = 2
allowed_next_workflows = ["{downstream_key}"]

[[nodes]]
id = "prep"
title = "准备节点"
kind = "task"
executor = "shell"
config = {{ command = "echo PREP_READY" }}

[[nodes]]
id = "flaky"
title = "首次失败自愈节点"
kind = "task"
executor = "shell"
config = {{ command = "if test '{{{{ manager_guidance | default('') }}}}' = 'apply-fix'; then echo HEALED_OK; else echo NEED_FIX >&2; exit 1; fi" }}
'''
    _, heal_run = ctx.create_and_run_workflow(heal_toml, jwt)
    ctx.poll_run_status(heal_run["id"], jwt, ("succeeded",), timeout_secs=60.0)

    heal_overview = ctx.api.json("GET", f"/api/v1/runs/{heal_run['id']}/manager", token=jwt)
    assert heal_overview["summary"]["total_interventions"] == 2, heal_overview
    assert heal_overview["summary"]["failure_interventions"] == 1, heal_overview
    assert heal_overview["interventions"][0]["decision_action"] == "retry_node", heal_overview
    assert heal_overview["interventions"][1]["decision_action"] == "trigger_workflow", heal_overview
    triggered_run_id = heal_overview["summary"]["triggered_run_id"]
    assert triggered_run_id, heal_overview

    child_detail = ctx.poll_run_status(triggered_run_id, jwt, ("succeeded",), timeout_secs=45.0)
    assert child_detail["run"]["parent_run_id"] == heal_run["id"], child_detail["run"]

    # 4. 预算上限护栏：max_interventions = 1 持续失败后必须落库 budget_exhausted 并终止为 failed
    ctx.reset_fake_llm(
        [
            _manager_decision_rule(
                "mgr-budget-retry",
                ["MGR_BUDGET_TOKEN", "故障处置任务"],
                {
                    "action": "retry_node",
                    "target_node_id": "always_fail",
                    "reason": "继续重试验证预算护栏",
                },
                "MGR_BUDGET_ACK",
            )
        ]
    )
    budget_toml = f'''
schema_version = "v1"
key = "e2e-mgr-budget-{ctx.sfx}"
name = "E2E 管理 Agent 预算护栏流"

[manager]
enabled = true
harness = "zhuye"
model = "openai/fake-gpt-4o"
prompt = "MGR_BUDGET_TOKEN"
max_interventions = 1
on_exhausted = "fail"

[[nodes]]
id = "always_fail"
title = "持续失败节点"
kind = "task"
executor = "shell"
config = {{ command = "exit 2" }}
'''
    _, budget_run = ctx.create_and_run_workflow(budget_toml, jwt)
    budget_detail = ctx.poll_run_status(budget_run["id"], jwt, ("failed",), timeout_secs=60.0)
    assert budget_detail["run"]["status"] == "failed"

    budget_overview = ctx.api.json("GET", f"/api/v1/runs/{budget_run['id']}/manager", token=jwt)
    ints = budget_overview["interventions"]
    assert len(ints) == 2, ints
    assert ints[0]["status"] == "decided", ints
    assert ints[1]["status"] == "budget_exhausted", ints
