"""S12 模型费率卡与成本报告、Deploy as API 命名端点、WebSocket 事件流、SubFlow + ArtifactPointer。"""

from __future__ import annotations

from lib.client import WsEventClient
from lib.context import E2EContext


def scenario_s12_pricing_endpoint_ws_subflow(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    pid = ctx.state["project_id"]
    native_wf_id = ctx.state["native_wf_id"]

    # 1. 模型费率卡配置与成本报告投影（基于 S3 已产生的真实 Fake LLM Token 用量）
    pricing = ctx.api.json(
        "POST",
        "/api/v1/pricing",
        {
            "provider": "zhuye",
            "model": "openai/fake-gpt-4o",
            "input_per_m_usd": 5.0,
            "output_per_m_usd": 15.0,
            "cache_read_per_m_usd": 1.0,
            "cache_write_per_m_usd": 2.0,
            "source": "public",
            "note": "E2E fake model rate card",
        },
        token=jwt,
    )
    assert pricing.get("provider") == "zhuye" and pricing.get("model") == "openai/fake-gpt-4o", pricing
    assert float(pricing.get("input_per_m_usd", 0.0)) == 5.0, pricing

    # 同步检查非管理员写费率卡必须被拒绝（403）
    ctx.api.raw(
        "POST",
        "/api/v1/pricing",
        {"provider": "zhuye", "model": "bad", "input_per_m_usd": 1.0},
        token=ctx.state["outsider_jwt"],
        expected=403,
    )

    cost_res = ctx.api.json(
        "GET", f"/api/v1/analytics/cost-report?project_id={pid}&days=7", token=jwt
    )
    report = cost_res["report"]
    assert int(report["total_input_tokens"]) > 0, cost_res
    assert float(report["total_cost_usd"]) > 0.0, cost_res
    assert int(cost_res["rate_card_size"]) >= 1, cost_res

    # 2. Deploy as API 命名运行端点（PUT /workflows/{id}/endpoint -> POST /run/{endpoint_name}）
    ep_wf_toml = f'''
schema_version = "v1"
key = "e2e-endpoint-wf-{ctx.sfx}"
name = "E2E Deploy as API 命名端点流"

[[nodes]]
id = "ep_echo"
title = "端点执行节点"
kind = "task"
executor = "shell"
config = {{ command = "echo EP_TAG={{{{ tag }}}}" }}
'''
    ep_wf = ctx.api.json(
        "POST",
        "/api/v1/workflows",
        {"project_id": pid, "source_toml": ep_wf_toml, "publish": True},
        token=jwt,
    )
    ep_name = f"e2e-ep-{ctx.sfx}"
    bind = ctx.api.json(
        "PUT",
        f"/api/v1/workflows/{ep_wf['id']}/endpoint",
        {"endpoint_name": ep_name},
        token=jwt,
    )
    assert bind["run_url"] == f"/api/v1/run/{ep_name}", bind

    ep_run = ctx.api.json(
        "POST",
        f"/api/v1/run/{ep_name}",
        {"inputs": {"tag": "deploy-ok"}, "skip_preflight": True},
        token=jwt,
    )
    assert ep_run["endpoint_name"] == ep_name and ep_run["workflow_id"] == ep_wf["id"], ep_run
    ep_detail = ctx.poll_run_status(ep_run["id"], jwt, ("succeeded",), timeout_secs=45.0)
    assert "EP_TAG=deploy-ok" in ep_detail["run"]["variables"]["nodes"]["ep_echo"]["stdout"]

    # 3. WebSocket 实时事件流、游标重置回放与增量推送（在暂停态非终态 Run 上验证双向控制帧）
    ws_wf_toml = f'''
schema_version = "v1"
key = "e2e-ws-live-{ctx.sfx}"
name = "E2E WebSocket 实时事件流"

[[nodes]]
id = "ws_step1"
title = "步骤 1"
kind = "task"
executor = "shell"
config = {{ command = "echo WS_STEP1_OK" }}

[nodes.interaction]
pause_after = true

[[nodes]]
id = "ws_step2"
title = "步骤 2"
kind = "task"
executor = "shell"
config = {{ command = "echo WS_STEP2_OK" }}
'''
    _, ws_run = ctx.create_and_run_workflow(ws_wf_toml, jwt)
    ws_run_id = ws_run["id"]
    ctx.poll_run_status(ws_run_id, jwt, ("paused",), timeout_secs=30.0)

    ws_base = ctx.args.base_url.replace("http://", "ws://").replace("https://", "wss://")
    ws_url = f"{ws_base}/api/v1/runs/{ws_run_id}/events/ws"
    with WsEventClient(ws_url, jwt, timeout=8.0) as ws:
        initial_events = []
        while True:
            msg = ws.recv_json(timeout=0.8)
            if msg is None:
                break
            if "seq" in msg:
                initial_events.append(msg)
        assert len(initial_events) >= 2, f"WebSocket 初始回放事件不足: {initial_events}"

        # 发送游标重置控制帧，断言重新收到完整历史事件
        ws.send_json({"after_seq": 0})
        replayed = []
        while len(replayed) < len(initial_events):
            msg = ws.recv_json(timeout=2.0)
            if msg is None:
                break
            if "seq" in msg:
                replayed.append(msg)
        assert len(replayed) == len(initial_events), (len(initial_events), len(replayed))
        assert replayed[0]["seq"] == initial_events[0]["seq"]

        # 放行暂停节点，断言 WebSocket 实时推送后续新增事件（LISTEN/NOTIFY）
        max_seq = max(int(ev["seq"]) for ev in initial_events)
        ws_detail = ctx.api.json("GET", f"/api/v1/runs/{ws_run_id}", token=jwt)
        ws_lock = next(
            a["lock_version"]
            for a in ws_detail["approvals"]
            if a["node_id"] == "ws_step1" and a["status"] == "pending"
        )
        ctx.api.json(
            "POST",
            f"/api/v1/runs/{ws_run_id}/nodes/ws_step1/input",
            {"action": "continue", "lock_version": ws_lock},
            token=jwt,
        )
        live_events = []
        while len(live_events) < 1:
            msg = ws.recv_json(timeout=5.0)
            if msg is None:
                break
            if "seq" in msg and int(msg["seq"]) > max_seq:
                live_events.append(msg)
        assert len(live_events) >= 1, "放行后未通过 WebSocket 收到增量实时事件"

    ctx.poll_run_status(ws_run_id, jwt, ("succeeded",), timeout_secs=30.0)

    # 清理绑定端点（保证后续不影响其他断言；同时验证解绑接口）
    ctx.api.json(
        "PUT", f"/api/v1/workflows/{native_wf_id}/endpoint", {"endpoint_name": None}, token=jwt
    )

    # 4. SubFlow 子工作流嵌套 + ArtifactPointer JSON 边条件路由
    child_key = f"e2e-subflow-child-{ctx.sfx}"
    child_toml = f'''
schema_version = "v1"
key = "{child_key}"
name = "E2E 子工作流"

[[nodes]]
id = "child_step"
title = "子流计算"
kind = "task"
executor = "shell"
config = {{ command = "echo CHILD_GREETING={{{{ greeting }}}}" }}
'''
    ctx.api.json(
        "POST",
        "/api/v1/workflows",
        {"project_id": pid, "source_toml": child_toml, "publish": True},
        token=jwt,
    )

    parent_toml = f'''
schema_version = "v1"
key = "e2e-subflow-parent-{ctx.sfx}"
name = "E2E SubFlow + ArtifactPointer 父流"

[[nodes]]
id = "call_child"
title = "调用子工作流"
kind = "sub_flow"
workflow_ref = "{child_key}"

[nodes.input_mapping]
greeting = "hello-from-parent-{ctx.sfx}"

[[nodes]]
id = "emit_decision_json"
title = "生成路由 JSON 产物"
kind = "task"
executor = "shell"
config = {{ command = "printf '{{\\\"status\\\":\\\"ready\\\"}}' > decision.json" }}

[[nodes.artifact_outputs]]
name = "decision_doc"
path = "decision.json"
media_type = "application/json"
required = true

[[nodes]]
id = "ready_branch"
title = "就绪分支"
kind = "task"
executor = "shell"
config = {{ command = "echo READY_BRANCH_HIT" }}

[[nodes]]
id = "blocked_branch"
title = "阻塞分支"
kind = "task"
executor = "shell"
config = {{ command = "echo BLOCKED_BRANCH_HIT" }}

[[edges]]
source = "call_child"
target = "emit_decision_json"

[[edges]]
source = "emit_decision_json"
target = "ready_branch"
condition = {{ type = "artifact_pointer", artifact = "decision_doc", pointer = "/status", equals = "ready" }}

[[edges]]
source = "emit_decision_json"
target = "blocked_branch"
condition = {{ type = "artifact_pointer", artifact = "decision_doc", pointer = "/status", equals = "blocked" }}
'''
    _, parent_run = ctx.create_and_run_workflow(parent_toml, jwt)
    p_detail = ctx.poll_run_status(parent_run["id"], jwt, ("succeeded",), timeout_secs=60.0)
    by_node = {nr["node_id"]: nr["status"] for nr in p_detail["node_runs"]}
    assert by_node.get("call_child") == "succeeded", by_node
    assert by_node.get("emit_decision_json") == "succeeded", by_node
    assert by_node.get("ready_branch") == "succeeded", by_node
    assert by_node.get("blocked_branch") == "skipped", by_node

    child_nr = next(nr for nr in p_detail["node_runs"] if nr["node_id"] == "call_child")
    child_run_id = child_nr["outputs"]["child_run_id"]
    child_detail = ctx.api.json("GET", f"/api/v1/runs/{child_run_id}", token=jwt)
    assert child_detail["run"]["parent_run_id"] == parent_run["id"], child_detail["run"]
    assert child_detail["run"]["status"] == "succeeded", child_detail["run"]
