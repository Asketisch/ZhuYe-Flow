"""S7 常驻沙盒生命周期 + S8 平台协作生态/运维/Runner/AI 工作台/MCP/CLI 全闭环。"""

from __future__ import annotations

import json
from pathlib import Path

from lib.context import E2EContext


def scenario_s7_persistent_sandbox_ide(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    pid = ctx.state["project_id"]

    sbx = ctx.api.json(
        "POST",
        "/api/v1/sandboxes",
        {
            "project_id": pid,
            "key": f"e2e-sbx-{ctx.sfx}",
            "name": "E2E 常驻本地沙盒",
            "driver": "auto",
            "init_commands": ["echo 'SANDBOX_INIT_OK' > init.txt"],
        },
        token=jwt,
    )
    sbx_id = sbx["id"]
    ready = ctx.poll_sandbox_ready(sbx_id, jwt)
    assert ready["status"] == "ready"

    ctx.api.json(
        "PUT",
        f"/api/v1/sandboxes/{sbx_id}/workspace/file",
        {"path": "src/hello.txt", "content": "sandbox file v1\n"},
        token=jwt,
    )
    read_res = ctx.api.json(
        "GET", f"/api/v1/sandboxes/{sbx_id}/workspace/file?path=src/hello.txt", token=jwt
    )
    assert "sandbox file v1" in read_res["content"]

    tree = ctx.api.json("GET", f"/api/v1/sandboxes/{sbx_id}/workspace/tree", token=jwt)
    assert len(tree.get("entries", [])) >= 1

    exec_res = ctx.api.json(
        "POST",
        f"/api/v1/sandboxes/{sbx_id}/workspace/exec",
        {"command": "cat init.txt && cat src/hello.txt"},
        token=jwt,
    )
    assert exec_res["exit_code"] == 0 and "SANDBOX_INIT_OK" in exec_res["stdout"]

    ctx.api.json("POST", f"/api/v1/sandboxes/{sbx_id}/reset", {}, token=jwt)
    ctx.poll_sandbox_ready(sbx_id, jwt)
    ctx.api.json("DELETE", f"/api/v1/sandboxes/{sbx_id}", token=jwt)


def scenario_s8_collaboration_ops_runner_mcp_and_cli(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    pat = ctx.state["pat_token"]
    pid = ctx.state["project_id"]
    wf_id = ctx.state["native_wf_id"]

    # 1. Issues 澄清/评论/派发 + MR 同步
    issue = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/issues",
        {"title": f"E2E 需求闭环 {ctx.sfx}", "priority": "high", "workflow_id": wf_id},
        token=jwt,
    )
    iid = issue["id"]
    clarified = ctx.api.json(
        "POST",
        f"/api/v1/issues/{iid}/clarify",
        {"question": "是否要求包含自测门禁", "apply_to_description": True},
        token=jwt,
    )
    assert clarified.get("clarification"), clarified

    ctx.api.json(
        "POST",
        f"/api/v1/issues/{iid}/comments",
        {"body": "E2E review comment"},
        token=jwt,
    )

    ctx.reset_fake_llm(
        [
            {
                "id": "issue-dispatch-rule",
                "match_contains": ["NATIVE_AGENT_TOKEN_88"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_iss_w",
                                "name": "write",
                                "arguments": {
                                    "path": "generated/app.txt",
                                    "content": f"built by fake-llm issue dispatch {ctx.sfx}\n",
                                },
                            }
                        ]
                    },
                    {
                        "tool_calls": [
                            {
                                "id": "call_iss_g",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "Issue dispatch ok"},
                            }
                        ]
                    },
                    {"text": "NATIVE_AGENT_FINAL_OK issue done"},
                ],
            }
        ]
    )
    dispatched = ctx.api.json(
        "POST",
        f"/api/v1/issues/{iid}/dispatch",
        {"workflow_id": wf_id, "skip_preflight": True},
        token=jwt,
    )
    disp_run_id = dispatched["run"]["id"]
    ctx.poll_run_status(disp_run_id, jwt, ("succeeded",), timeout_secs=45.0)

    mr = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/mrs",
        {
            "issue_id": iid,
            "run_id": disp_run_id,
            "repository_id": ctx.state["repo_id"],
            "mr_url": f"https://git.internal.local/org/repo/pull/{ctx.sfx}",
            "source_branch": f"flow/{ctx.sfx}",
            "target_branch": "main",
            "title": f"feat: E2E {ctx.sfx}",
        },
        token=jwt,
    )
    synced = ctx.api.json(
        "POST", f"/api/v1/mrs/{mr['id']}/sync", {"status": "merged"}, token=jwt
    )
    assert synced["status"] == "merged", synced

    # 2. Webhook + Extended Schedule + Cron Preview + Run Now + Bot & Room
    cron_prev = ctx.api.json(
        "POST",
        "/api/v1/schedules/cron-preview",
        {"cron_expr": "*/15 * * * *", "count": 3},
        token=jwt,
    )
    assert len(cron_prev.get("next_occurrences", [])) == 3, cron_prev

    sched = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/schedules-ext",
        {
            "workflow_id": wf_id,
            "name": f"E2E 巡检 {ctx.sfx}",
            "cron_expr": "0 * * * *",
            "task_mode": "workflow",
            "skip_preflight": True,
        },
        token=jwt,
    )
    sched_id = sched["id"]
    ctx.api.json(
        "POST", f"/api/v1/projects/{pid}/schedules-ext/{sched_id}/run", {}, token=jwt
    )
    execs = ctx.api.json("GET", f"/api/v1/schedules/{sched_id}/executions", token=jwt)
    assert len(execs.get("items", [])) >= 1, execs

    hook = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/webhooks",
        {"workflow_id": wf_id, "name": f"E2E Hook {ctx.sfx}"},
        token=jwt,
    )
    hook_id = hook["webhook"]["id"]
    hook_sec = hook["secret"]
    ctx.api.json(
        "POST",
        f"/api/v1/webhooks/{hook_id}/trigger",
        {},
        headers={"x-zhuye-flow-secret": hook_sec},
    )

    bot = ctx.api.json(
        "POST",
        "/api/v1/notification-bots",
        {
            "project_id": pid,
            "scope": "project",
            "channel": "webhook",
            "name": f"E2E Bot {ctx.sfx}",
            "webhook_url": f"{ctx.args.fake_llm_url}/_mock/webhook-sink",
            "secret": "wh-test-secret",
        },
        token=jwt,
    )
    bot_test = ctx.api.json(
        "POST", f"/api/v1/notification-bots/{bot['id']}/test", {}, token=jwt
    )
    assert bot_test.get("status") == "sent", bot_test
    deliveries = ctx.mock.json("GET", "/_mock/webhook-deliveries")["deliveries"]
    assert len(deliveries) >= 1, deliveries

    room = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/rooms",
        {"title": f"E2E War Room {ctx.sfx}", "topic": "发布协同"},
        token=jwt,
    )
    ctx.api.json(
        "POST",
        f"/api/v1/rooms/{room['id']}/messages",
        {"content": "E2E smoke check confirmed."},
        token=jwt,
    )

    # 3. 知识市场 + SkillHub + AI 工作台 + Analytics
    ctx.api.json(
        "POST",
        "/api/v1/mcp-market/github/install",
        {"project_id": pid},
        token=jwt,
    )
    ctx.api.json(
        "POST",
        "/api/v1/skillhub/install",
        {"project_id": pid, "slug": "rust-audit"},
        token=jwt,
    )
    ast_models = ctx.api.json("GET", "/api/v1/assistant/models", token=pat)
    assert len(ast_models.get("executors", [])) >= 1, ast_models

    chat = ctx.api.json(
        "POST",
        "/api/v1/assistant/chat",
        {
            "project_id": pid,
            "message": "请结合项目工作流与需求触发分析建议",
            "executor_id": "zhuye",
            "model": "openai/fake-gpt-4o",
            "permission_mode": "confirm",
        },
        token=pat,
    )
    assert chat["generation"]["status"] == "waiting_confirm", chat
    ctx.api.json(
        "POST",
        f"/api/v1/assistant/generations/{chat['generation']['id']}/confirm",
        {"decision": "approve"},
        token=pat,
    )

    analytics = ctx.api.json("GET", "/api/v1/analytics", token=jwt)
    assert int(analytics.get("total_runs", 0)) >= 1, analytics

    # 4. Runner 绑定码 + 真实 `zhuye-flow runner --once` 子进程保活探针
    bind = ctx.api.json(
        "POST",
        "/api/v1/runners/bind-codes",
        {"project_id": pid, "label": f"e2e-runner-{ctx.sfx}"},
        token=jwt,
    )
    ctx.run_cli(
        [
            "runner",
            "--url",
            ctx.args.base_url,
            "--bind-code",
            bind["bind_code"],
            "--name",
            f"e2e-mac-runner-{ctx.sfx}",
            "--once",
        ]
    )
    runners = ctx.api.json("GET", "/api/v1/runners", token=jwt)
    assert any(r["name"] == f"e2e-mac-runner-{ctx.sfx}" for r in runners.get("items", []))

    # 5. HTTP `/mcp` 与 `zhuye-flow mcp` stdio 桥接子进程验证
    mcp_list = ctx.api.json(
        "POST",
        "/mcp",
        {"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}},
        token=pat,
    )
    tool_names = [t["name"] for t in mcp_list["result"]["tools"]]
    assert "evaluate_run" in tool_names and "assistant_chat" in tool_names, tool_names

    rpc_req = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 22,
            "method": "tools/call",
            "params": {
                "name": "evaluate_run",
                "arguments": {"run_id": ctx.state["native_run_id"]},
            },
        }
    )
    stdio_proc = ctx.run_cli(
        ["mcp", "--url", ctx.args.base_url, "--token", pat],
        stdin_text=rpc_req + "\n",
    )
    stdio_resp = json.loads(stdio_proc.stdout.strip().splitlines()[-1])
    assert stdio_resp["id"] == 22 and stdio_resp["result"]["isError"] is False, stdio_resp

    # 6. `zhuye-flow validate` 与 `zhuye-flow exec` 一次性 CLI 工作流闭环（经 Fake LLM）
    root_dir = Path(__file__).resolve().parents[3]
    ctx.run_cli(
        [
            "validate",
            str(root_dir / "templates/sops/generic-backend-delivery.toml"),
            "--templates-dir",
            str(root_dir / "templates"),
        ]
    )

    ctx.reset_fake_llm(
        [
            {
                "id": "cli-exec-rule",
                "match_contains": ["CLI_EXEC_TOKEN_55"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_cli_exec",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "CLI exec fake LLM ok"},
                            }
                        ]
                    },
                    {"text": "CLI_EXEC_FINAL_OK"},
                ],
            }
        ]
    )
    exec_toml = Path(ctx.args.workdir) / f"cli_exec_{ctx.sfx}.toml"
    exec_toml.write_text(
        f'''
schema_version = "v1"
key = "e2e-cli-exec-{ctx.sfx}"
name = "CLI Exec Fake LLM 测试流"

[[nodes]]
id = "cli_agent"
title = "CLI Agent 节点"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "CLI_EXEC_TOKEN_55: 请验证并提交门禁。"
''',
        encoding="utf-8",
    )
    exec_proc = ctx.run_cli(
        [
            "exec",
            str(exec_toml),
            "--database-url",
            ctx.args.database_url,
            "--artifacts-dir",
            str(Path(ctx.args.workdir) / "cli_artifacts"),
            "--workspace-dir",
            str(Path(ctx.args.workdir) / "cli_workspaces"),
        ],
        timeout=60.0,
    )
    exec_reqs = ctx.get_fake_requests()
    assert any(
        "CLI_EXEC_TOKEN_55" in r["last_user_text"] for r in exec_reqs
    ), f"`zhuye-flow exec` 未调用 Fake LLM: {exec_reqs}\nstdout={exec_proc.stdout}"
