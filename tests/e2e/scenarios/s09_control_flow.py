"""S9 Agent 内部自纠错循环 + 条件路由 + Join 汇合 + 运行期取消。"""

from __future__ import annotations

from lib.context import E2EContext


def scenario_s9_self_loop_route_label_join_and_cancel(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]

    ctx.reset_fake_llm(
        [
            {
                "id": "self-loop-iter1-fail-gate",
                "priority": 10,
                "max_executions": 1,
                "match_contains": ["SELF_LOOP_TOKEN_77"],
                "steps": [{"text": "Attempt 1 without creating ready.flag"}],
            },
            {
                "id": "self-loop-iter2-fix-and-route",
                "priority": 30,
                "match_contains": ["SELF_LOOP_TOKEN_77", "内部自纠错"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_sl_write",
                                "name": "write",
                                "arguments": {"path": "ready.flag", "content": "ready\n"},
                            }
                        ]
                    },
                    {
                        "tool_calls": [
                            {
                                "id": "call_sl_gate",
                                "name": "submit_gate_result",
                                "arguments": {
                                    "decision": "pass",
                                    "reason": "Fixed verification gate in self-loop iteration 2",
                                    "route": ["fast_track"],
                                },
                            }
                        ]
                    },
                    {"text": "SELF_LOOP_RECOVERED_AND_ROUTED"},
                ],
            },
        ]
    )

    wf_toml = f'''
schema_version = "v1"
key = "e2e-self-loop-route-{ctx.sfx}"
name = "E2E 自纠错循环与条件路由汇合流"

[[nodes]]
id = "coder"
title = "自纠错与条件路由 Agent"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "请执行 SELF_LOOP_TOKEN_77 确保 ready.flag 存在并路由至 fast_track。"

[[nodes.verification]]
name = "check_ready_flag"
commands = ["test -f ready.flag"]
required = true

[nodes.self_loop]
enabled = true
max_iterations = 2
on_exhausted = "fail"

[[nodes]]
id = "branch_fast"
title = "快速路径"
kind = "task"
executor = "shell"
config = {{ command = "echo fast-path-ok" }}

[[nodes]]
id = "branch_slow"
title = "慢速旁路"
kind = "task"
executor = "shell"
config = {{ command = "echo slow-path-ok" }}

[[nodes]]
id = "join_done"
title = "条件汇合节点"
kind = "join"
join_rule = "none_failed_min_one_success"

[[edges]]
source = "coder"
target = "branch_fast"
condition = {{ type = "route_label", values = ["fast_track"] }}

[[edges]]
source = "coder"
target = "branch_slow"
condition = {{ type = "route_label", values = ["slow_track"] }}

[[edges]]
source = "branch_fast"
target = "join_done"

[[edges]]
source = "branch_slow"
target = "join_done"
'''
    _, run = ctx.create_and_run_workflow(wf_toml, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=60.0)
    assert detail["run"]["status"] == "succeeded"

    by_node = {nr["node_id"]: nr["status"] for nr in detail["node_runs"]}
    assert by_node.get("coder") == "succeeded", by_node
    assert by_node.get("branch_fast") == "succeeded", by_node
    assert by_node.get("branch_slow") == "skipped", by_node
    assert by_node.get("join_done") == "succeeded", by_node

    reqs = ctx.get_fake_requests()
    assert any("内部自纠错" in r["last_user_text"] for r in reqs), reqs

    # 2. 运行取消控制校验（cancel in-flight Run）
    cancel_toml = f'''
schema_version = "v1"
key = "e2e-cancel-check-{ctx.sfx}"
name = "E2E 取消运行测试流"

[[nodes]]
id = "slow_shell"
title = "长耗时节点"
kind = "task"
executor = "shell"
config = {{ command = "sleep 15 && echo never" }}
'''
    _, crun = ctx.create_and_run_workflow(cancel_toml, jwt)
    ctx.poll_run_status(crun["id"], jwt, ("running", "succeeded"), timeout_secs=15.0)
    ctx.api.json("POST", f"/api/v1/runs/{crun['id']}/cancel", {}, token=jwt)
    cdetail = ctx.poll_run_status(crun["id"], jwt, ("cancelled",), timeout_secs=20.0)
    assert cdetail["run"]["status"] == "cancelled", cdetail
