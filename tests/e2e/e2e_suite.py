#!/usr/bin/env python3
"""
ZhuYe-Flow 全链路端到端（E2E）测试套件（基于可编程伪装 LLM HTTP 服务）。

覆盖范围：
  S1. 服务健康检查、OpenAPI/Capabilities 清单与 Web 前端静态资源托管验证
  S2. 用户注册/登录/Refresh/PAT 签发与校验、业务域/项目/RBAC、Host Trust 与本地 Git 仓库校验
  S3. 真实 `ZhuYeNativeHarness`（OpenAI SSE 伪装 LLM）多轮工具调用（`workflow_get_var` / `write` / `submit_gate_result`）、
      Role/Rule/Skill/Knowledge 注入、确定性 Verification Gate、静态 Preview 站点、Workspace IDE 与 6 维 AI 评估
  S4. 多模型协议伪装 LLM 路由（Anthropic `/v1/messages` SSE + Ollama `/api/chat` NDJSON）
  S5. 跨节点返工环（Rework）、人工审批挂起/驳回/放行、陈旧 Artifact 清理与 `finally_nodes` 收尾
  S6. 外部 CLI Harness（`claude-code` 伪装二进制 + 真实 `flow-gate-mcp` stdio 子进程 + 加密项目凭据透传）
  S7. 常驻沙盒生命周期（创建/就绪/读写文件/执行命令/Reset/删除）
  S8. 平台协作生态与 CLI 子命令（Issue 澄清/看板/派发/MR、扩展定时调度/Cron 预览/Webhook、Bot/协作室、
      Runner 绑定与 `zhuye-flow runner --once`、AI 工作台、知识库/MCP 市场/SkillHub、
      HTTP `/mcp` + `zhuye-flow mcp` stdio、以及 `zhuye-flow validate` / `exec`）
"""

from __future__ import annotations

import argparse
import http.client
import json
import os
import queue
import re
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from pathlib import Path
from typing import Any


class E2EFailure(AssertionError):
    """端到端断言失败异常。"""


def _pretty(data: Any) -> str:
    try:
        return json.dumps(data, ensure_ascii=False)[:1000]
    except Exception:  # noqa: BLE001
        return repr(data)[:1000]


class ApiClient:
    """轻量 HTTP JSON / 文本 / SSE 客户端。"""

    def __init__(self, base_url: str) -> None:
        self.base = base_url.rstrip("/")

    def raw(
        self,
        method: str,
        path: str,
        body: Any = None,
        token: str | None = None,
        headers: dict[str, str] | None = None,
        expected: int | tuple[int, ...] = (200, 201),
        timeout: float = 30.0,
    ) -> tuple[int, bytes, dict[str, str]]:
        url = path if path.startswith("http") else f"{self.base}{path}"
        hdrs = dict(headers or {})
        data: bytes | None = None
        if body is not None:
            if isinstance(body, (bytes, bytearray)):
                data = bytes(body)
            elif isinstance(body, str):
                data = body.encode("utf-8")
            else:
                data = json.dumps(body, ensure_ascii=False).encode("utf-8")
                hdrs.setdefault("Content-Type", "application/json")
        if token:
            hdrs["Authorization"] = f"Bearer {token}"

        req = urllib.request.Request(url, data=data, headers=hdrs, method=method.upper())
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                status = resp.status
                raw_bytes = resp.read()
                resp_hdrs = {k.lower(): v for k, v in resp.headers.items()}
        except urllib.error.HTTPError as err:
            status = err.code
            raw_bytes = err.read()
            resp_hdrs = {k.lower(): v for k, v in err.headers.items()}
        except Exception as exc:  # noqa: BLE001
            raise E2EFailure(f"{method} {url} 请求异常: {exc}") from exc

        exp_tuple = (expected,) if isinstance(expected, int) else expected
        if status not in exp_tuple:
            txt = raw_bytes.decode("utf-8", errors="replace")
            raise E2EFailure(
                f"{method} {url} 期望状态码 {exp_tuple}，实际 {status}: {txt[:800]}"
            )
        return status, raw_bytes, resp_hdrs

    def json(
        self,
        method: str,
        path: str,
        body: Any = None,
        token: str | None = None,
        headers: dict[str, str] | None = None,
        expected: int | tuple[int, ...] = 200,
    ) -> Any:
        _, raw, _ = self.raw(method, path, body=body, token=token, headers=headers, expected=expected)
        return json.loads(raw.decode("utf-8"))


class SseCollector:
    """后台订阅 SSE 事件流，验证实时推进事件而不依赖轮询假象。"""

    def __init__(self, url: str, token: str) -> None:
        self.url = url
        self.token = token
        self.events: list[dict[str, Any]] = []
        self._stop = threading.Event()
        self._error: str | None = None
        self._thread = threading.Thread(target=self._run, daemon=True)

    def start(self) -> None:
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()
        self._thread.join(timeout=3.0)

    def _run(self) -> None:
        parsed = urllib.parse.urlparse(self.url)
        conn_cls = (
            http.client.HTTPSConnection
            if parsed.scheme == "https"
            else http.client.HTTPConnection
        )
        path = parsed.path + (f"?{parsed.query}" if parsed.query else "")
        conn = conn_cls(parsed.hostname, parsed.port, timeout=15)
        try:
            conn.request(
                "GET",
                path,
                headers={
                    "Authorization": f"Bearer {self.token}",
                    "Accept": "text/event-stream",
                },
            )
            resp = conn.getresponse()
            if resp.status != 200:
                self._error = f"SSE status {resp.status}"
                return
            event_name = ""
            data_lines: list[str] = []
            while not self._stop.is_set():
                line_bytes = resp.fp.readline()
                if not line_bytes:
                    break
                line = line_bytes.decode("utf-8", errors="replace").rstrip("\r\n")
                if line == "":
                    if data_lines:
                        raw_data = "\n".join(data_lines)
                        try:
                            payload = json.loads(raw_data)
                        except json.JSONDecodeError:
                            payload = raw_data
                        self.events.append({"event": event_name or "message", "data": payload})
                        event_name = ""
                        data_lines.clear()
                elif line.startswith("event:"):
                    event_name = line[6:].strip()
                elif line.startswith("data:"):
                    data_lines.append(line[5:].strip())
        except Exception as exc:  # noqa: BLE001
            if not self._stop.is_set():
                self._error = str(exc)
        finally:
            conn.close()


class E2ERunner:
    def __init__(self, args: argparse.Namespace) -> None:
        self.args = args
        self.api = ApiClient(args.base_url)
        self.mock = ApiClient(args.fake_llm_url)
        self.sfx = uuid.uuid4().hex[:8]
        self.state: dict[str, Any] = {}
        self.results: list[dict[str, Any]] = []

    def reset_fake_llm(self, rules: list[dict[str, Any]] | None = None) -> None:
        self.mock.json("POST", "/_mock/reset", {"clear_rules": True})
        if rules:
            self.mock.json("POST", "/_mock/scenario", {"mode": "replace", "rules": rules})

    def get_fake_requests(self) -> list[dict[str, Any]]:
        return self.mock.json("GET", "/_mock/requests")["requests"]

    def poll_run_status(
        self,
        run_id: str,
        token: str,
        target_statuses: tuple[str, ...] = ("succeeded",),
        timeout_secs: float = 45.0,
    ) -> dict[str, Any]:
        deadline = time.time() + timeout_secs
        last_detail: dict[str, Any] = {}
        while time.time() < deadline:
            detail = self.api.json("GET", f"/api/v1/runs/{run_id}", token=token)
            last_detail = detail
            status = detail["run"]["status"]
            if status in target_statuses:
                return detail
            if status in ("failed", "cancelled") and status not in target_statuses:
                raise E2EFailure(
                    f"Run {run_id} 意外终止 status={status}: err={detail['run'].get('error_message')} detail={_pretty(detail)}"
                )
            time.sleep(0.35)
        raise E2EFailure(
            f"Run {run_id} 在 {timeout_secs}s 内未到达状态 {target_statuses}，最后状态={_pretty(last_detail)}"
        )

    def poll_sandbox_ready(self, sbx_id: str, token: str, timeout_secs: float = 20.0) -> dict[str, Any]:
        deadline = time.time() + timeout_secs
        last: dict[str, Any] = {}
        while time.time() < deadline:
            last = self.api.json("GET", f"/api/v1/sandboxes/{sbx_id}", token=token)
            if last.get("status") == "ready":
                return last
            if last.get("status") == "error":
                raise E2EFailure(f"Sandbox {sbx_id} 进入错误状态: {_pretty(last)}")
            time.sleep(0.25)
        raise E2EFailure(f"Sandbox {sbx_id} 超时未就绪: {_pretty(last)}")

    def run_cli(self, cli_args: list[str], stdin_text: str | None = None, timeout: float = 30.0) -> subprocess.CompletedProcess[str]:
        cmd = [self.args.zhuye_flow_bin, *cli_args]
        proc = subprocess.run(
            cmd,
            input=stdin_text,
            text=True,
            capture_output=True,
            timeout=timeout,
            env=os.environ.copy(),
        )
        if proc.returncode != 0:
            raise E2EFailure(
                f"CLI `{ ' '.join(cmd) }` 失败 (code={proc.returncode}):\nstdout={proc.stdout}\nstderr={proc.stderr}"
            )
        return proc

    def scenario_s1_health_and_web_bundle(self) -> None:
        health = self.api.json("GET", "/healthz")
        assert health.get("status") == "ok", health

        fake_health = self.mock.json("GET", "/health")
        assert fake_health.get("status") == "ok", fake_health

        openapi = self.api.json("GET", "/api/v1/system/openapi.json")
        assert "paths" in openapi and len(openapi["paths"]) > 10, "OpenAPI paths incomplete"

        if self.args.static_enabled:
            _, html_bytes, hdrs = self.api.raw("GET", "/", expected=200)
            html = html_bytes.decode("utf-8", errors="replace")
            assert "<div id=\"root\"" in html or "<html" in html.lower(), "index.html invalid"
            assert "text/html" in hdrs.get("content-type", ""), hdrs
            m = re.search(r'src="(/assets/[^"]+\.js)"', html)
            assert m, f"Vite bundle script not found in index.html: {html[:500]}"
            js_path = m.group(1)
            _, js_bytes, _ = self.api.raw("GET", js_path, expected=200)
            assert len(js_bytes) > 1024, f"Web bundle {js_path} 体积过小"

    def scenario_s2_auth_rbac_and_git_repo(self) -> None:
        admin_email = f"admin-{self.sfx}@example.com"
        dev_email = f"dev-{self.sfx}@example.com"
        reg_admin = self.api.json(
            "POST",
            "/api/v1/auth/register",
            {"email": admin_email, "password": "Password123!", "display_name": "E2E Admin"},
        )
        admin_jwt = reg_admin["access_token"]
        refresh_tok = reg_admin["refresh_token"]

        refreshed = self.api.json(
            "POST", "/api/v1/auth/refresh", {"refresh_token": refresh_tok}
        )
        assert refreshed.get("access_token"), refreshed
        admin_jwt = refreshed["access_token"]

        me = self.api.json("GET", "/api/v1/auth/me", token=admin_jwt)
        assert me["email"] == admin_email, me

        pat = self.api.json(
            "POST",
            "/api/v1/auth/api-tokens",
            {"name": f"e2e-pat-{self.sfx}", "scopes": ["*"]},
            token=admin_jwt,
        )
        pat_token = pat["token"]
        assert pat_token.startswith("zf_pat_"), pat
        pat_id = pat["record"]["id"]
        reveal = self.api.json(
            "GET", f"/api/v1/auth/api-tokens/{pat_id}/reveal", token=admin_jwt
        )
        assert reveal["token"] == pat_token

        caps = self.api.json("GET", "/api/v1/capabilities", token=pat_token)
        assert caps.get("service") or caps.get("capabilities") or isinstance(caps, dict)
        models_info = self.api.json("GET", "/api/v1/executor-models", token=pat_token)
        assert len(models_info["items"]) >= 10

        reg_dev = self.api.json(
            "POST",
            "/api/v1/auth/register",
            {"email": dev_email, "password": "Password123!", "display_name": "E2E Dev"},
        )
        dev_jwt = reg_dev["access_token"]
        dev_uid = reg_dev["user"]["id"]

        dom = self.api.json(
            "POST",
            "/api/v1/business-domains",
            {"slug": f"e2e-dom-{self.sfx}", "name": "端到端核心域"},
            token=admin_jwt,
        )
        proj = self.api.json(
            "POST",
            "/api/v1/projects",
            {"slug": f"e2e-proj-{self.sfx}", "name": f"E2E Project {self.sfx}"},
            token=admin_jwt,
        )
        pid = proj["id"]

        self.api.json(
            "POST",
            f"/api/v1/projects/{pid}/business-domain",
            {"business_domain_id": dom["id"], "note": "e2e bind"},
            token=admin_jwt,
        )
        self.api.json(
            "PUT",
            f"/api/v1/projects/{pid}/members",
            {"user_id": dev_uid, "role": "maintainer"},
            token=admin_jwt,
        )

        self.api.json(
            "POST",
            "/api/v1/platform/hosts",
            {
                "kind": "https",
                "host": "git.internal.local",
                "port": 443,
                "fingerprint": "SHA256:e2e-mock-fp",
            },
            token=admin_jwt,
        )

        # 构造本地临时 Git 仓库并验证真实 git ls-remote 校验路径
        git_src = Path(self.args.workdir) / f"sample-repo-{self.sfx}"
        git_src.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "init", "-b", "main"], cwd=git_src, check=True, capture_output=True)
        subprocess.run(["git", "config", "user.email", "e2e@example.com"], cwd=git_src, check=True)
        subprocess.run(["git", "config", "user.name", "E2E"], cwd=git_src, check=True)
        (git_src / "README.md").write_text("# E2E Sample Repo\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=git_src, check=True)
        subprocess.run(["git", "commit", "-m", "init"], cwd=git_src, check=True, capture_output=True)

        repo = self.api.json(
            "POST",
            f"/api/v1/projects/{pid}/repositories",
            {
                "name": "local-e2e-repo",
                "repo_url": str(git_src),
                "default_branch": "main",
                "work_branch_prefix": "flow/",
            },
            token=dev_jwt,
        )
        repo_id = repo["id"]
        verified = self.api.json(
            "POST", f"/api/v1/repositories/{repo_id}/verify", {}, token=dev_jwt
        )
        assert verified.get("reachable") or verified.get("ok"), verified

        # 创建项目级环境变量凭据供外部 CLI 测试节点透传 FAKE_LLM_URL
        self.api.json(
            "POST",
            "/api/v1/credentials",
            {
                "scope": "project_shared",
                "project_id": pid,
                "name": "FAKE_LLM_URL",
                "kind": "env_secret",
                "secret_value": self.args.fake_llm_url,
            },
            token=admin_jwt,
        )

        self.state.update(
            {
                "admin_jwt": admin_jwt,
                "dev_jwt": dev_jwt,
                "pat_token": pat_token,
                "dom_id": dom["id"],
                "project_id": pid,
                "repo_id": repo_id,
                "git_src": str(git_src),
            }
        )

    def scenario_s3_zhuye_native_openai_multi_turn_tools(self) -> None:
        jwt = self.state["admin_jwt"]
        pid = self.state["project_id"]

        role_key = f"e2e-coder-{self.sfx}"
        rule_key = f"e2e-rule-{self.sfx}"
        skill_key = f"e2e-skill-{self.sfx}"

        self.api.json(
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
        self.api.json(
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
        self.api.json(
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
        # 挂载一个项目知识库连接器，验证引擎自动拼接到 Agent Prompt
        kb = self.api.json(
            "POST",
            "/api/v1/knowledge/connectors",
            {
                "scope": "project",
                "project_id": pid,
                "provider": "weknora",
                "name": "E2E 系统设计知识库",
                "description": "微内核工作流架构参考",
                "kb_id": f"kb-e2e-{self.sfx}",
            },
            token=jwt,
        )
        assert kb["id"]

        # 为伪装 OpenAI 服务端编写 4 步多轮工具调用剧本
        self.reset_fake_llm(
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
                                        "content": f"built by fake-llm native agent ({self.sfx})\n",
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
key = "e2e-native-openai-{self.sfx}"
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
feature_name = "fake-llm-widget-{self.sfx}"

[sandbox]
mode = "persistent"
driver = "auto"
sandbox_ref = "e2e-native-{self.sfx}"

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
config = {{ command = "mkdir -p dist && cat generated/app.txt > dist/app.txt && echo '<h1>Fake LLM Native Agent Preview {self.sfx}</h1>' > dist/index.html" }}
'''
        wf = self.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": wf_toml, "publish": True},
            token=jwt,
        )
        wf_id = wf["id"]

        run = self.api.json(
            "POST",
            f"/api/v1/workflows/{wf_id}/runs",
            {"skip_preflight": True, "repository_id": self.state["repo_id"], "base_branch": "main"},
            token=jwt,
        )
        run_id = run["id"]

        sse = SseCollector(f"{self.args.base_url}/api/v1/runs/{run_id}/events", jwt)
        sse.start()
        try:
            detail = self.poll_run_status(run_id, jwt, ("succeeded",), timeout_secs=60.0)
        finally:
            sse.stop()

        # 1. 断言 Fake LLM 服务端捕获到全部 4 轮 HTTP OpenAI 请求与角色/规则/知识库注入
        reqs = self.get_fake_requests()
        openai_reqs = [r for r in reqs if r["endpoint"] == "openai"]
        assert len(openai_reqs) == 4, f"期望 4 轮 OpenAI 工具交互请求，实际 {len(openai_reqs)}: {_pretty(openai_reqs)}"
        first_prompt = openai_reqs[0]["last_user_text"]
        assert "ROLE_MARKER_773" in first_prompt, "Role prompt 未注入"
        assert "RULE_MARKER_991" in first_prompt, "Rule 内容未注入"
        assert "E2E 系统设计知识库" in first_prompt, "Knowledge Connector 未注入"
        assert f"fake-llm-widget-{self.sfx}" in first_prompt, "Minijinja 变量未严格渲染"
        assert "submit_gate_result" in openai_reqs[0]["tool_names"]
        assert "workflow_get_var" in openai_reqs[0]["tool_names"]
        assert "write" in openai_reqs[0]["tool_names"]

        # 验证 Turn 1 收到了 feature_name 变量查询真实返回值
        assert f"fake-llm-widget-{self.sfx}" in openai_reqs[1]["latest_tool_result"], openai_reqs[1]

        # 2. 断言 Token 用量累计、SSE 事件、Workspace 文件、Artifact、Preview 与 AI Eval
        run_usage = detail["run"].get("usage_totals") or {}
        assert int(run_usage.get("input_tokens", 0)) > 0, detail["run"]
        assert int(run_usage.get("output_tokens", 0)) > 0, detail["run"]
        assert len(sse.events) > 0, f"SSE 未收到实时事件: error={sse._error}"

        ws_tree = self.api.json("GET", f"/api/v1/runs/{run_id}/workspace/tree", token=jwt)
        paths = [item["path"] for item in ws_tree.get("entries", [])]
        assert any("generated/app.txt" in p or "generated" in p for p in paths), ws_tree

        ws_file = self.api.json(
            "GET", f"/api/v1/runs/{run_id}/workspace/file?path=generated/app.txt", token=jwt
        )
        assert f"built by fake-llm native agent ({self.sfx})" in ws_file["content"], ws_file

        ws_exec = self.api.json(
            "POST",
            f"/api/v1/runs/{run_id}/workspace/exec",
            {"command": "cat generated/app.txt"},
            token=jwt,
        )
        assert ws_exec["exit_code"] == 0 and self.sfx in ws_exec["stdout"], ws_exec

        _, logs_bytes, _ = self.api.raw("GET", f"/api/v1/runs/{run_id}/logs.txt", token=jwt)
        logs_text = logs_bytes.decode("utf-8", errors="replace")
        assert f"# ZhuYe-Flow Run {run_id}" in logs_text, logs_text[:800]
        assert "native_code" in logs_text, logs_text[:800]
        native_nr = [nr for nr in detail["node_runs"] if nr["node_id"] == "native_code"][0]
        assert "NATIVE_AGENT_FINAL_OK" in str(native_nr.get("outputs", {})), native_nr

        arts = detail.get("artifacts", [])
        assert len(arts) >= 1, detail
        art_id = arts[0]["id"]
        _, art_prev_bytes, _ = self.api.raw("GET", f"/api/v1/artifacts/{art_id}/preview", token=jwt)
        assert self.sfx.encode("utf-8") in art_prev_bytes, art_prev_bytes

        _, preview_html, _ = self.api.raw(
            "GET", f"/api/v1/runs/{run_id}/preview/site/", token=jwt
        )
        assert f"Fake LLM Native Agent Preview {self.sfx}".encode("utf-8") in preview_html

        eval_res = self.api.json("GET", f"/api/v1/runs/{run_id}/eval", token=jwt)
        assert float(eval_res["overall_score"]) >= 70.0, eval_res

        self.state["native_wf_id"] = wf_id
        self.state["native_run_id"] = run_id

    def scenario_s4_multi_protocol_anthropic_and_ollama(self) -> None:
        jwt = self.state["admin_jwt"]
        pid = self.state["project_id"]

        self.reset_fake_llm(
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
key = "e2e-multi-proto-{self.sfx}"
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
        wf = self.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": wf_toml, "publish": True},
            token=jwt,
        )
        run = self.api.json(
            "POST",
            f"/api/v1/workflows/{wf['id']}/runs",
            {"skip_preflight": True},
            token=jwt,
        )
        detail = self.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=45.0)
        assert detail["run"]["status"] == "succeeded"

        reqs = self.get_fake_requests()
        endpoints = {r["endpoint"] for r in reqs}
        assert "anthropic" in endpoints, f"未捕获到 Anthropic /v1/messages 请求: {reqs}"
        assert "ollama" in endpoints, f"未捕获到 Ollama /api/chat 请求: {reqs}"

    def scenario_s5_rework_approval_reject_and_finally(self) -> None:
        jwt = self.state["admin_jwt"]
        pid = self.state["project_id"]

        self.reset_fake_llm(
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
key = "e2e-rework-approve-{self.sfx}"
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
        wf = self.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": wf_toml, "publish": True},
            token=jwt,
        )
        run = self.api.json(
            "POST",
            f"/api/v1/workflows/{wf['id']}/runs",
            {"skip_preflight": True},
            token=jwt,
        )
        run_id = run["id"]

        # 第一次等待人工审批暂停（期间应已发生过 implement -> review(rework) -> implement -> review(pass) -> release_gate）
        self.poll_run_status(run_id, jwt, ("waiting_approval",), timeout_secs=60.0)
        reqs_phase1 = self.get_fake_requests()
        assert any(
            "FEEDBACK_FROM_FAKE_REVIEW" in r["last_user_text"] for r in reqs_phase1
        ), f"打回返工意见未注入上游 implement Prompt: {_pretty(reqs_phase1)}"

        # 模拟人工驳回一次，再重新批准
        self.api.json(
            "POST",
            f"/api/v1/runs/{run_id}/reject",
            {"feedback": "HUMAN_REJECT_NOTE_55: add verification note", "reject_to": "implement"},
            token=jwt,
        )
        self.poll_run_status(run_id, jwt, ("waiting_approval",), timeout_secs=60.0)

        reqs_phase2 = self.get_fake_requests()
        assert any(
            "HUMAN_REJECT_NOTE_55" in r["last_user_text"] for r in reqs_phase2
        ), "人工审批驳回意见未注入返工节点"

        approvals = self.api.json("GET", "/api/v1/approvals?only_pending=true", token=jwt)
        pending_for_run = [a for a in approvals.get("items", []) if a.get("run_id") == run_id]
        assert len(pending_for_run) == 1, approvals
        app_row = pending_for_run[0]
        self.api.json(
            "POST",
            f"/api/v1/approvals/{app_row['id']}/decide",
            {"decision": "approve", "feedback": "LGTM", "lock_version": app_row["lock_version"]},
            token=jwt,
        )

        final_detail = self.poll_run_status(run_id, jwt, ("succeeded",), timeout_secs=45.0)
        assert final_detail["run"]["status"] == "succeeded"

        marker_arts = [
            a for a in final_detail.get("artifacts", []) if a.get("name") == "finally_marker"
        ]
        assert len(marker_arts) >= 1, final_detail
        _, marker_bytes, _ = self.api.raw(
            "GET", f"/api/v1/artifacts/{marker_arts[-1]['id']}/download", token=jwt
        )
        assert b"FINALLY_EXECUTED_OK" in marker_bytes, marker_bytes

    def scenario_s6_external_cli_harness_and_gate_mcp(self) -> None:
        jwt = self.state["admin_jwt"]
        pid = self.state["project_id"]

        self.reset_fake_llm(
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
key = "e2e-external-cli-{self.sfx}"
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
        wf = self.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": wf_toml, "publish": True},
            token=jwt,
        )
        run = self.api.json(
            "POST",
            f"/api/v1/workflows/{wf['id']}/runs",
            {"skip_preflight": True},
            token=jwt,
        )
        detail = self.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=45.0)
        assert detail["run"]["status"] == "succeeded"

        reqs = self.get_fake_requests()
        assert any(
            r["endpoint"] == "anthropic" and "EXT_CLI_MARKER_321" in r["last_user_text"]
            for r in reqs
        ), f"外部 CLI 未经 FAKE_LLM_URL 命中 Fake Anthropic 端点: {reqs}"

        ext_arts = [a for a in detail.get("artifacts", []) if a.get("name") == "ext_out"]
        assert len(ext_arts) >= 1, detail
        _, ext_bytes, _ = self.api.raw(
            "GET", f"/api/v1/artifacts/{ext_arts[0]['id']}/download", token=jwt
        )
        assert b"EXT_CLI_FAKE_LLM_ACK" in ext_bytes, ext_bytes

    def scenario_s7_persistent_sandbox_ide(self) -> None:
        jwt = self.state["admin_jwt"]
        pid = self.state["project_id"]

        sbx = self.api.json(
            "POST",
            "/api/v1/sandboxes",
            {
                "project_id": pid,
                "key": f"e2e-sbx-{self.sfx}",
                "name": "E2E 常驻本地沙盒",
                "driver": "auto",
                "init_commands": ["echo 'SANDBOX_INIT_OK' > init.txt"],
            },
            token=jwt,
        )
        sbx_id = sbx["id"]
        ready = self.poll_sandbox_ready(sbx_id, jwt)
        assert ready["status"] == "ready"

        self.api.json(
            "PUT",
            f"/api/v1/sandboxes/{sbx_id}/workspace/file",
            {"path": "src/hello.txt", "content": "sandbox file v1\n"},
            token=jwt,
        )
        read_res = self.api.json(
            "GET", f"/api/v1/sandboxes/{sbx_id}/workspace/file?path=src/hello.txt", token=jwt
        )
        assert "sandbox file v1" in read_res["content"]

        tree = self.api.json("GET", f"/api/v1/sandboxes/{sbx_id}/workspace/tree", token=jwt)
        assert len(tree.get("entries", [])) >= 1

        exec_res = self.api.json(
            "POST",
            f"/api/v1/sandboxes/{sbx_id}/workspace/exec",
            {"command": "cat init.txt && cat src/hello.txt"},
            token=jwt,
        )
        assert exec_res["exit_code"] == 0 and "SANDBOX_INIT_OK" in exec_res["stdout"]

        self.api.json("POST", f"/api/v1/sandboxes/{sbx_id}/reset", {}, token=jwt)
        self.poll_sandbox_ready(sbx_id, jwt)
        self.api.json("DELETE", f"/api/v1/sandboxes/{sbx_id}", token=jwt)

    def scenario_s8_collaboration_ops_runner_mcp_and_cli(self) -> None:
        jwt = self.state["admin_jwt"]
        pat = self.state["pat_token"]
        pid = self.state["project_id"]
        wf_id = self.state["native_wf_id"]

        # 1. Issues 澄清/评论/派发 + MR 同步
        issue = self.api.json(
            "POST",
            f"/api/v1/projects/{pid}/issues",
            {"title": f"E2E 需求闭环 {self.sfx}", "priority": "high", "workflow_id": wf_id},
            token=jwt,
        )
        iid = issue["id"]
        clarified = self.api.json(
            "POST",
            f"/api/v1/issues/{iid}/clarify",
            {"question": "是否要求包含自测门禁", "apply_to_description": True},
            token=jwt,
        )
        assert clarified.get("clarification"), clarified

        self.api.json(
            "POST",
            f"/api/v1/issues/{iid}/comments",
            {"body": "E2E review comment"},
            token=jwt,
        )

        self.reset_fake_llm(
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
                                        "content": f"built by fake-llm issue dispatch {self.sfx}\n",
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
        dispatched = self.api.json(
            "POST",
            f"/api/v1/issues/{iid}/dispatch",
            {"workflow_id": wf_id, "skip_preflight": True},
            token=jwt,
        )
        disp_run_id = dispatched["run"]["id"]
        self.poll_run_status(disp_run_id, jwt, ("succeeded",), timeout_secs=45.0)

        mr = self.api.json(
            "POST",
            f"/api/v1/projects/{pid}/mrs",
            {
                "issue_id": iid,
                "run_id": disp_run_id,
                "repository_id": self.state["repo_id"],
                "mr_url": f"https://git.internal.local/org/repo/pull/{self.sfx}",
                "source_branch": f"flow/{self.sfx}",
                "target_branch": "main",
                "title": f"feat: E2E {self.sfx}",
            },
            token=jwt,
        )
        synced = self.api.json(
            "POST", f"/api/v1/mrs/{mr['id']}/sync", {"status": "merged"}, token=jwt
        )
        assert synced["status"] == "merged", synced

        # 2. Webhook + Extended Schedule + Cron Preview + Run Now + Bot & Room
        cron_prev = self.api.json(
            "POST",
            "/api/v1/schedules/cron-preview",
            {"cron_expr": "*/15 * * * *", "count": 3},
            token=jwt,
        )
        assert len(cron_prev.get("next_occurrences", [])) == 3, cron_prev

        sched = self.api.json(
            "POST",
            f"/api/v1/projects/{pid}/schedules-ext",
            {
                "workflow_id": wf_id,
                "name": f"E2E 巡检 {self.sfx}",
                "cron_expr": "0 * * * *",
                "task_mode": "workflow",
                "skip_preflight": True,
            },
            token=jwt,
        )
        sched_id = sched["id"]
        self.api.json(
            "POST", f"/api/v1/projects/{pid}/schedules-ext/{sched_id}/run", {}, token=jwt
        )
        execs = self.api.json("GET", f"/api/v1/schedules/{sched_id}/executions", token=jwt)
        assert len(execs.get("items", [])) >= 1, execs

        hook = self.api.json(
            "POST",
            f"/api/v1/projects/{pid}/webhooks",
            {"workflow_id": wf_id, "name": f"E2E Hook {self.sfx}"},
            token=jwt,
        )
        hook_id = hook["webhook"]["id"]
        hook_sec = hook["secret"]
        self.api.json(
            "POST",
            f"/api/v1/webhooks/{hook_id}/trigger",
            {},
            headers={"x-zhuye-flow-secret": hook_sec},
        )

        bot = self.api.json(
            "POST",
            "/api/v1/notification-bots",
            {
                "project_id": pid,
                "scope": "project",
                "channel": "webhook",
                "name": f"E2E Bot {self.sfx}",
                "webhook_url": f"{self.args.fake_llm_url}/_mock/webhook-sink",
                "secret": "wh-test-secret",
            },
            token=jwt,
        )
        bot_test = self.api.json(
            "POST", f"/api/v1/notification-bots/{bot['id']}/test", {}, token=jwt
        )
        assert bot_test.get("status") == "sent", bot_test
        deliveries = self.mock.json("GET", "/_mock/webhook-deliveries")["deliveries"]
        assert len(deliveries) >= 1, deliveries

        room = self.api.json(
            "POST",
            f"/api/v1/projects/{pid}/rooms",
            {"title": f"E2E War Room {self.sfx}", "topic": "发布协同"},
            token=jwt,
        )
        self.api.json(
            "POST",
            f"/api/v1/rooms/{room['id']}/messages",
            {"content": "E2E smoke check confirmed."},
            token=jwt,
        )

        # 3. 知识市场 + SkillHub + AI 工作台 + Analytics
        self.api.json(
            "POST",
            "/api/v1/mcp-market/github/install",
            {"project_id": pid},
            token=jwt,
        )
        self.api.json(
            "POST",
            "/api/v1/skillhub/install",
            {"project_id": pid, "slug": "rust-audit"},
            token=jwt,
        )
        ast_models = self.api.json("GET", "/api/v1/assistant/models", token=pat)
        assert len(ast_models.get("executors", [])) >= 1, ast_models

        chat = self.api.json(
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
        self.api.json(
            "POST",
            f"/api/v1/assistant/generations/{chat['generation']['id']}/confirm",
            {"decision": "approve"},
            token=pat,
        )

        analytics = self.api.json("GET", "/api/v1/analytics", token=jwt)
        assert int(analytics.get("total_runs", 0)) >= 1, analytics

        # 4. Runner 绑定码 + 真实 `zhuye-flow runner --once` 子进程保活探针
        bind = self.api.json(
            "POST",
            "/api/v1/runners/bind-codes",
            {"project_id": pid, "label": f"e2e-runner-{self.sfx}"},
            token=jwt,
        )
        self.run_cli(
            [
                "runner",
                "--url",
                self.args.base_url,
                "--bind-code",
                bind["bind_code"],
                "--name",
                f"e2e-mac-runner-{self.sfx}",
                "--once",
            ]
        )
        runners = self.api.json("GET", "/api/v1/runners", token=jwt)
        assert any(r["name"] == f"e2e-mac-runner-{self.sfx}" for r in runners.get("items", []))

        # 5. HTTP `/mcp` 与 `zhuye-flow mcp` stdio 桥接子进程验证
        mcp_list = self.api.json(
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
                    "arguments": {"run_id": self.state["native_run_id"]},
                },
            }
        )
        stdio_proc = self.run_cli(
            ["mcp", "--url", self.args.base_url, "--token", pat],
            stdin_text=rpc_req + "\n",
        )
        stdio_resp = json.loads(stdio_proc.stdout.strip().splitlines()[-1])
        assert stdio_resp["id"] == 22 and stdio_resp["result"]["isError"] is False, stdio_resp

        # 6. `zhuye-flow validate` 与 `zhuye-flow exec` 一次性 CLI 工作流闭环（经 Fake LLM）
        root_dir = Path(__file__).resolve().parents[2]
        self.run_cli(
            [
                "validate",
                str(root_dir / "templates/sops/generic-backend-delivery.toml"),
                "--templates-dir",
                str(root_dir / "templates"),
            ]
        )

        self.reset_fake_llm(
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
        exec_toml = Path(self.args.workdir) / f"cli_exec_{self.sfx}.toml"
        exec_toml.write_text(
            f'''
schema_version = "v1"
key = "e2e-cli-exec-{self.sfx}"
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
        exec_proc = self.run_cli(
            [
                "exec",
                str(exec_toml),
                "--database-url",
                self.args.database_url,
                "--artifacts-dir",
                str(Path(self.args.workdir) / "cli_artifacts"),
                "--workspace-dir",
                str(Path(self.args.workdir) / "cli_workspaces"),
            ],
            timeout=60.0,
        )
        exec_reqs = self.get_fake_requests()
        assert any(
            "CLI_EXEC_TOKEN_55" in r["last_user_text"] for r in exec_reqs
        ), f"`zhuye-flow exec` 未调用 Fake LLM: {exec_reqs}\nstdout={exec_proc.stdout}"

    def scenario_s9_self_loop_route_label_join_and_cancel(self) -> None:
        jwt = self.state["admin_jwt"]
        pid = self.state["project_id"]

        # 1. Agent Self-Loop（验证门禁失败 -> 内部自纠错修复）+ RouteLabel 条件分支 + Join 汇合
        self.reset_fake_llm(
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
key = "e2e-self-loop-route-{self.sfx}"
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
        wf = self.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": wf_toml, "publish": True},
            token=jwt,
        )
        run = self.api.json(
            "POST",
            f"/api/v1/workflows/{wf['id']}/runs",
            {"skip_preflight": True},
            token=jwt,
        )
        detail = self.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=60.0)
        assert detail["run"]["status"] == "succeeded"

        by_node = {nr["node_id"]: nr["status"] for nr in detail["node_runs"]}
        assert by_node.get("coder") == "succeeded", by_node
        assert by_node.get("branch_fast") == "succeeded", by_node
        assert by_node.get("branch_slow") == "skipped", by_node
        assert by_node.get("join_done") == "succeeded", by_node

        reqs = self.get_fake_requests()
        assert any("内部自纠错" in r["last_user_text"] for r in reqs), reqs

        # 2. 运行取消控制校验（cancel in-flight Run）
        cancel_toml = f'''
schema_version = "v1"
key = "e2e-cancel-check-{self.sfx}"
name = "E2E 取消运行测试流"

[[nodes]]
id = "slow_shell"
title = "长耗时节点"
kind = "task"
executor = "shell"
config = {{ command = "sleep 15 && echo never" }}
'''
        cwf = self.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": cancel_toml, "publish": True},
            token=jwt,
        )
        crun = self.api.json(
            "POST",
            f"/api/v1/workflows/{cwf['id']}/runs",
            {"skip_preflight": True},
            token=jwt,
        )
        self.poll_run_status(crun["id"], jwt, ("running", "succeeded"), timeout_secs=15.0)
        self.api.json("POST", f"/api/v1/runs/{crun['id']}/cancel", {}, token=jwt)
        cdetail = self.poll_run_status(crun["id"], jwt, ("cancelled",), timeout_secs=20.0)
        assert cdetail["run"]["status"] == "cancelled", cdetail

    def execute_all(self) -> int:
        scenarios = [
            ("S1_health_and_web_bundle", self.scenario_s1_health_and_web_bundle),
            ("S2_auth_rbac_and_git_repo", self.scenario_s2_auth_rbac_and_git_repo),
            ("S3_zhuye_native_openai_multi_turn", self.scenario_s3_zhuye_native_openai_multi_turn_tools),
            ("S4_multi_protocol_anthropic_ollama", self.scenario_s4_multi_protocol_anthropic_and_ollama),
            ("S5_rework_approval_reject_finally", self.scenario_s5_rework_approval_reject_and_finally),
            ("S6_external_cli_and_gate_mcp", self.scenario_s6_external_cli_harness_and_gate_mcp),
            ("S7_persistent_sandbox_ide", self.scenario_s7_persistent_sandbox_ide),
            ("S8_collab_ops_runner_mcp_cli", self.scenario_s8_collaboration_ops_runner_mcp_and_cli),
            ("S9_self_loop_route_join_cancel", self.scenario_s9_self_loop_route_label_join_and_cancel),
        ]
        # 若指定单场景调试，先自动运行其前置基础场景（S1/S2/S3视需要）
        selected = self.args.scenario
        if selected:
            needed: list[str] = [selected]
            if selected != "S1_health_and_web_bundle":
                if "S2_auth_rbac_and_git_repo" not in needed and selected != "S2_auth_rbac_and_git_repo":
                    needed.insert(0, "S2_auth_rbac_and_git_repo")
                if selected == "S8_collab_ops_runner_mcp_cli" and "S3_zhuye_native_openai_multi_turn" not in needed:
                    needed.insert(1, "S3_zhuye_native_openai_multi_turn")
            scenarios = [(n, fn) for (n, fn) in scenarios if n in needed]

        total_t0 = time.monotonic()
        print(f"=== ZhuYe-Flow 端到端测试开始 (sfx={self.sfx}, base={self.args.base_url}, fake_llm={self.args.fake_llm_url}) ===", flush=True)
        for name, fn in scenarios:
            t0 = time.monotonic()
            print(f"-> 运行场景 {name} ...", flush=True)
            fn()
            elapsed = round(time.monotonic() - t0, 3)
            self.results.append({"name": name, "status": "passed", "elapsed_secs": elapsed})
            print(f"[PASS] {name} ({elapsed}s)", flush=True)

        total_elapsed = round(time.monotonic() - total_t0, 3)
        report = {
            "status": "passed",
            "sfx": self.sfx,
            "total_elapsed_secs": total_elapsed,
            "scenarios": self.results,
        }
        report_path = Path(self.args.workdir) / "e2e_report.json"
        report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
        print(f"=== 全部 {len(self.results)} 个端到端场景通过，总耗时 {total_elapsed}s（报告：{report_path}）===", flush=True)
        return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="ZhuYe-Flow 端到端全功能测试执行器")
    parser.add_argument("--base-url", required=True)
    parser.add_argument("--fake-llm-url", required=True)
    parser.add_argument("--zhuye-flow-bin", required=True)
    parser.add_argument("--database-url", required=True)
    parser.add_argument("--workdir", required=True)
    parser.add_argument("--static-enabled", action="store_true")
    parser.add_argument("--scenario", default=None)
    args = parser.parse_args()

    runner = E2ERunner(args)
    return runner.execute_all()


if __name__ == "__main__":
    raise SystemExit(main())
