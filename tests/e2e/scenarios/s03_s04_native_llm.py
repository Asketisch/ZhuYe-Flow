"""S3 原生 ZhuYe OpenAI 多轮工具闭环 + S4 Anthropic/Ollama 多协议伪装流。"""

from __future__ import annotations

from lib.client import SseCollector, pretty
from lib.context import E2EContext


def scenario_s3_zhuye_native_openai_multi_turn_tools(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    pid = ctx.state["project_id"]

    role_key = f"e2e-coder-{ctx.sfx}"
    rule_key = f"e2e-rule-{ctx.sfx}"
    skill_key = f"e2e-skill-{ctx.sfx}"

    ctx.api.json(
        "POST",
        "/api/v1/rules",
        {
            "project_id": pid,
            "spec": {
                "key": rule_key,
                "name": "E2E 代码审计规范",
                "description": "强制输出生成文件路径与验证报告",
                "content": "RULE_MARKER_991: Always write file before calling submit_gate_result.",
                "priority": 90,
            },
        },
        token=jwt,
    )
    ctx.api.json(
        "POST",
        "/api/v1/skills",
        {
            "project_id": pid,
            "spec": {
                "key": skill_key,
                "name": "E2E Builder Skill",
                "content": "SKILL_MARKER_442: Follow deterministic verification.",
            },
        },
        token=jwt,
    )
    ctx.api.json(
        "POST",
        "/api/v1/roles",
        {
            "project_id": pid,
            "spec": {
                "key": role_key,
                "name": "E2E 原生开发代理",
                "description": "通过 Fake HTTP LLM 驱动的原生 Agent",
                "prompt": "ROLE_MARKER_773: Implement requested feature carefully.",
                "readonly": False,
                "default_harness": "zhuye",
                "default_model": "openai/fake-gpt-4o",
                "rules": [rule_key],
                "skills": [skill_key],
            },
        },
        token=jwt,
    )
    kb = ctx.api.json(
        "POST",
        "/api/v1/knowledge/connectors",
        {
            "scope": "project",
            "project_id": pid,
            "provider": "weknora",
            "name": "E2E 系统设计知识库",
            "description": "微内核工作流架构参考",
            "kb_id": f"kb-e2e-{ctx.sfx}",
        },
        token=jwt,
    )
    assert kb["id"]

    ctx.reset_fake_llm(
        [
            {
                "id": "native-multi-turn-rule",
                "match_contains": ["NATIVE_AGENT_TOKEN_88"],
                "steps": [
                    {
                        "thinking": "Turn 0: read workflow variable feature_name.",
                        "tool_calls": [
                            {
                                "id": "call_get_var",
                                "name": "workflow_get_var",
                                "arguments": {"key": "feature_name"},
                            }
                        ],
                    },
                    {
                        "thinking": "Turn 1: write generated file into workspace.",
                        "tool_calls": [
                            {
                                "id": "call_write_file",
                                "name": "write",
                                "arguments": {
                                    "path": "generated/app.txt",
                                    "content": f"built by fake-llm native agent ({ctx.sfx})\n",
                                },
                            }
                        ],
                    },
                    {
                        "thinking": "Turn 2: submit structured gate result pass.",
                        "tool_calls": [
                            {
                                "id": "call_gate_pass",
                                "name": "submit_gate_result",
                                "arguments": {
                                    "decision": "pass",
                                    "reason": "Created generated/app.txt cleanly via fake LLM tools",
                                    "summary": "4-turn native ZhuYe tool loop completed",
                                },
                            }
                        ],
                    },
                    {
                        "text": "NATIVE_AGENT_FINAL_OK: 已完成变量读取、文件写入与门禁提交。",
                        "usage": {"input_tokens": 220, "output_tokens": 64, "cached_tokens": 32},
                    },
                ],
            }
        ]
    )

    wf_toml = f'''
schema_version = "v1"
key = "e2e-native-openai-{ctx.sfx}"
name = "E2E 原生 Fake LLM 多轮工具流"

[metadata]
metric_category = "feature"

[metadata.preview]
enabled = true
node_id = "package_site"
source_path = "dist"
index_file = "index.html"
spa_fallback = true

[defaults]
feature_name = "fake-llm-widget-{ctx.sfx}"

[sandbox]
mode = "persistent"
driver = "auto"
sandbox_ref = "e2e-native-{ctx.sfx}"

[[nodes]]
id = "native_code"
title = "原生 Agent 多轮开发"
kind = "agent"
role_ref = "{role_key}"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "请执行 NATIVE_AGENT_TOKEN_88 完成功能 {{{{ feature_name }}}}。"

[[nodes.verification]]
name = "verify_generated_app"
commands = ["test -f generated/app.txt && grep -q 'built by fake-llm' generated/app.txt"]
required = true

[[nodes.artifact_outputs]]
name = "app_note"
path = "generated/app.txt"
required = true

[[nodes]]
id = "package_site"
title = "打包静态预览与报告"
kind = "task"
executor = "shell"
config = {{ command = "mkdir -p dist && cat generated/app.txt > dist/app.txt && echo '<h1>Fake LLM Native Agent Preview {ctx.sfx}</h1>' > dist/index.html" }}
'''
    wf, run = ctx.create_and_run_workflow(
        wf_toml,
        jwt,
        extra={"repository_id": ctx.state["repo_id"], "base_branch": "main"},
    )
    wf_id = wf["id"]
    run_id = run["id"]

    sse = SseCollector(f"{ctx.args.base_url}/api/v1/runs/{run_id}/events", jwt)
    sse.start()
    try:
        detail = ctx.poll_run_status(run_id, jwt, ("succeeded",), timeout_secs=60.0)
    finally:
        sse.stop()

    reqs = ctx.get_fake_requests()
    openai_reqs = [r for r in reqs if r["endpoint"] == "openai"]
    assert len(openai_reqs) == 4, f"期望 4 轮 OpenAI 工具交互请求，实际 {len(openai_reqs)}: {pretty(openai_reqs)}"
    first_prompt = openai_reqs[0]["last_user_text"]
    assert "ROLE_MARKER_773" in first_prompt, "Role prompt 未注入"
    assert "RULE_MARKER_991" in first_prompt, "Rule 内容未注入"
    assert "E2E 系统设计知识库" in first_prompt, "Knowledge Connector 未注入"
    assert f"fake-llm-widget-{ctx.sfx}" in first_prompt, "Minijinja 变量未严格渲染"
    assert "submit_gate_result" in openai_reqs[0]["tool_names"]
    assert "workflow_get_var" in openai_reqs[0]["tool_names"]
    assert "write" in openai_reqs[0]["tool_names"]
    assert f"fake-llm-widget-{ctx.sfx}" in openai_reqs[1]["latest_tool_result"], openai_reqs[1]

    run_usage = detail["run"].get("usage_totals") or {}
    assert int(run_usage.get("input_tokens", 0)) > 0, detail["run"]
    assert int(run_usage.get("output_tokens", 0)) > 0, detail["run"]
    assert len(sse.events) > 0, f"SSE 未收到实时事件: error={sse._error}"

    ws_tree = ctx.api.json("GET", f"/api/v1/runs/{run_id}/workspace/tree", token=jwt)
    paths = [item["path"] for item in ws_tree.get("entries", [])]
    assert any("generated/app.txt" in p or "generated" in p for p in paths), ws_tree

    ws_file = ctx.api.json(
        "GET", f"/api/v1/runs/{run_id}/workspace/file?path=generated/app.txt", token=jwt
    )
    assert f"built by fake-llm native agent ({ctx.sfx})" in ws_file["content"], ws_file

    ws_exec = ctx.api.json(
        "POST",
        f"/api/v1/runs/{run_id}/workspace/exec",
        {"command": "cat generated/app.txt"},
        token=jwt,
    )
    assert ws_exec["exit_code"] == 0 and ctx.sfx in ws_exec["stdout"], ws_exec

    _, logs_bytes, _ = ctx.api.raw("GET", f"/api/v1/runs/{run_id}/logs.txt", token=jwt)
    logs_text = logs_bytes.decode("utf-8", errors="replace")
    assert f"# ZhuYe-Flow Run {run_id}" in logs_text, logs_text[:800]
    assert "native_code" in logs_text, logs_text[:800]
    native_nr = [nr for nr in detail["node_runs"] if nr["node_id"] == "native_code"][0]
    assert "NATIVE_AGENT_FINAL_OK" in str(native_nr.get("outputs", {})), native_nr

    arts = detail.get("artifacts", [])
    assert len(arts) >= 1, detail
    art_id = arts[0]["id"]
    _, art_prev_bytes, _ = ctx.api.raw("GET", f"/api/v1/artifacts/{art_id}/preview", token=jwt)
    assert ctx.sfx.encode("utf-8") in art_prev_bytes, art_prev_bytes

    _, preview_html, _ = ctx.api.raw("GET", f"/api/v1/runs/{run_id}/preview/site/", token=jwt)
    assert f"Fake LLM Native Agent Preview {ctx.sfx}".encode("utf-8") in preview_html

    eval_res = ctx.api.json("GET", f"/api/v1/runs/{run_id}/eval", token=jwt)
    assert float(eval_res["overall_score"]) >= 70.0, eval_res

    ctx.state["native_wf_id"] = wf_id
    ctx.state["native_run_id"] = run_id


def scenario_s4_multi_protocol_anthropic_and_ollama(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]

    ctx.reset_fake_llm(
        [
            {
                "id": "anthropic-node-rule",
                "match_contains": ["ANTHROPIC_STEP_99"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_ant_gate",
                                "name": "submit_gate_result",
                                "arguments": {
                                    "decision": "pass",
                                    "reason": "Anthropic fake stream passed",
                                },
                            }
                        ]
                    },
                    {"text": "Anthropic step completed cleanly."},
                ],
            },
            {
                "id": "ollama-node-rule",
                "match_contains": ["OLLAMA_STEP_77"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_ol_gate",
                                "name": "submit_gate_result",
                                "arguments": {
                                    "decision": "pass",
                                    "reason": "Ollama fake NDJSON stream passed",
                                },
                            }
                        ]
                    },
                    {"text": "Ollama step completed cleanly."},
                ],
            },
        ]
    )

    wf_toml = f'''
schema_version = "v1"
key = "e2e-multi-proto-{ctx.sfx}"
name = "E2E Anthropic + Ollama 多协议伪装流"

[[nodes]]
id = "claude_step"
title = "Anthropic 协议节点"
kind = "agent"
harness = "zhuye"
model = "anthropic/fake-claude"
node_prompt = "执行 ANTHROPIC_STEP_99 分析任务并调用门禁上报。"

[[nodes]]
id = "ollama_step"
title = "Ollama 协议节点"
kind = "agent"
harness = "zhuye"
model = "ollama/fake-ollama"
node_prompt = "执行 OLLAMA_STEP_77 本地验证并调用门禁上报。"
'''
    _, run = ctx.create_and_run_workflow(wf_toml, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=45.0)
    assert detail["run"]["status"] == "succeeded"

    reqs = ctx.get_fake_requests()
    endpoints = {r["endpoint"] for r in reqs}
    assert "anthropic" in endpoints, f"未捕获到 Anthropic /v1/messages 请求: {reqs}"
    assert "ollama" in endpoints, f"未捕获到 Ollama /api/chat 请求: {reqs}"
