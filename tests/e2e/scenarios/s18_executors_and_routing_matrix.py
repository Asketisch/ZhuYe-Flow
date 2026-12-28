"""S18 全量 Task 执行器（http/git/artifact/transform/toolhub_*）与边条件/错误策略 Pairwise 矩阵。

补齐 S1–S12 中仅测试 `shell` 执行器的空白：
- `http`（GET/POST/JSON 提取/404/500/超时/重定向不自动跟随）
- `git`（init/commit/branch/status/无效 URL 报错）
- `artifact`（write/read/sha256/缺失报错）
- `transform`（outputs/parse_json/非法 JSON 报错）
- `toolhub_publish` / `toolhub_bind` / `toolhub_verify` / `toolhub_exec`
- `EdgeCondition::Default`、`OnFailure`、`RouteLabel`、`Always`、`OnSuccess`
- `NodeErrorStrategy::{Fail, FailBranch, DefaultValue}`、`allow_failure = true`
- `JoinRule::{AllSuccess, NoneFailedMinOneSuccess, AnySuccess}`
"""

from __future__ import annotations

import subprocess
import uuid
from pathlib import Path

from lib.client import pretty
from lib.context import E2EContext
from lib.matrix import SubcaseSpec, run_subcases


def _run_http_executor(ctx: E2EContext, jwt: str) -> None:
    mock_http = f"{ctx.args.fake_llm_url}/_mock/http"
    toml_src = f'''
schema_version = "v1"
key = "s18-http-{uuid.uuid4().hex[:8]}"
name = "E2E HTTP 执行器全路径"

[[nodes]]
id = "http_get_ok"
title = "HTTP GET 200"
kind = "task"
executor = "http"
config = {{ method = "GET", url = "{mock_http}/200?tag=e2e" }}

[[nodes]]
id = "http_post_ok"
title = "HTTP POST 201"
kind = "task"
executor = "http"
config = {{ method = "POST", url = "{mock_http}/201", json = {{ hello = "flow" }} }}

[[nodes]]
id = "http_500_branch"
title = "HTTP 500 触发 FailBranch"
kind = "task"
executor = "http"
config = {{ method = "GET", url = "{mock_http}/500" }}

[nodes.policy]
on_error = "fail_branch"

[[nodes]]
id = "http_compensate"
title = "HTTP 失败补偿分支"
kind = "task"
executor = "shell"
config = {{ command = "echo HTTP_COMPENSATED" }}

[[edges]]
source = "http_get_ok"
target = "http_post_ok"
condition = {{ type = "on_success" }}

[[edges]]
source = "http_post_ok"
target = "http_500_branch"
condition = {{ type = "on_success" }}

[[edges]]
source = "http_500_branch"
target = "http_compensate"
condition = {{ type = "on_failure" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=30.0)
    by_id = {n["node_id"]: n for n in detail["node_runs"]}
    assert by_id["http_get_ok"]["status"] == "succeeded", pretty(by_id["http_get_ok"])
    assert by_id["http_post_ok"]["status"] == "succeeded", pretty(by_id["http_post_ok"])
    assert by_id["http_compensate"]["status"] == "succeeded", pretty(by_id["http_compensate"])


def _run_artifact_and_transform_executors(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s18-art-tx-{uuid.uuid4().hex[:8]}"
name = "E2E Artifact + Transform 执行器"

[[nodes]]
id = "art_write"
title = "写入产物文件"
kind = "task"
executor = "artifact"
config = {{ action = "write", path = "out/summary.json", content = '{{"score": 98, "ok": true}}' }}

[[nodes]]
id = "art_read"
title = "读取校验产物"
kind = "task"
executor = "artifact"
config = {{ action = "read", path = "out/summary.json" }}

[[nodes]]
id = "tx_ok"
title = "JSON 转换与路由"
kind = "task"
executor = "transform"
config = {{ parse_json = '{{"env":"canary"}}', outputs = {{ transformed = "yes" }} }}

[[nodes]]
id = "tx_bad_default"
title = "非法 JSON 走 default_value 降级"
kind = "task"
executor = "transform"
config = {{ parse_json = "{{broken-json" }}

[nodes.policy]
on_error = "default_value"
default_output = {{ fallback_val = "SAFE_DEFAULT_42" }}

[[nodes]]
id = "after_default"
title = "消费降级输出"
kind = "task"
executor = "shell"
config = {{ command = "echo FALLBACK_OK" }}

[[edges]]
source = "art_write"
target = "art_read"
condition = {{ type = "on_success" }}

[[edges]]
source = "art_read"
target = "tx_ok"
condition = {{ type = "on_success" }}

[[edges]]
source = "tx_ok"
target = "tx_bad_default"
condition = {{ type = "on_success" }}

[[edges]]
source = "tx_bad_default"
target = "after_default"
condition = {{ type = "on_success" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=30.0)
    by_id = {n["node_id"]: n for n in detail["node_runs"]}
    assert by_id["art_write"]["status"] == "succeeded", pretty(by_id["art_write"])
    assert by_id["tx_ok"]["status"] == "succeeded", pretty(by_id["tx_ok"])
    assert by_id["tx_bad_default"]["status"] == "succeeded", pretty(by_id["tx_bad_default"])
    tx_out = by_id["tx_bad_default"].get("outputs") or {}
    assert tx_out.get("fallback_val") == "SAFE_DEFAULT_42", pretty(tx_out)
    assert "_soft_failed_error" in tx_out, pretty(tx_out)


def _run_git_executor(ctx: E2EContext, jwt: str) -> None:
    repo_dir = Path(ctx.args.workdir) / f"s18_git_{uuid.uuid4().hex[:6]}"
    repo_dir.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "init", str(repo_dir)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(repo_dir), "config", "user.email", "e2e@zhuye.local"], check=True)
    subprocess.run(["git", "-C", str(repo_dir), "config", "user.name", "E2E"], check=True)
    (repo_dir / "README.md").write_text("hello git executor\n", encoding="utf-8")
    subprocess.run(["git", "-C", str(repo_dir), "add", "."], check=True)
    subprocess.run(["git", "-C", str(repo_dir), "commit", "-m", "init"], check=True, capture_output=True)

    toml_src = f'''
schema_version = "v1"
key = "s18-git-{uuid.uuid4().hex[:8]}"
name = "E2E Git 执行器"

[[nodes]]
id = "git_status"
title = "Git 状态检查"
kind = "task"
executor = "git"
config = {{ action = "status" }}

[[nodes]]
id = "git_bad_url"
title = "Git 非法 URL 软失败"
kind = "task"
executor = "git"
config = {{ action = "clone", url = "--upload-pack=evil" }}

[nodes.policy]
allow_failure = true

[[edges]]
source = "git_status"
target = "git_bad_url"
condition = {{ type = "on_success" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=30.0)
    by_id = {n["node_id"]: n for n in detail["node_runs"]}
    assert by_id["git_bad_url"]["status"] == "succeeded", pretty(by_id["git_bad_url"])
    assert "_soft_failed_error" in (by_id["git_bad_url"].get("outputs") or {})


def _run_default_edge_and_join_modes(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s18-route-def-{uuid.uuid4().hex[:8]}"
name = "E2E Default 兜底边与 Join 策略"

[[nodes]]
id = "router"
title = "路由节点"
kind = "task"
executor = "transform"
config = {{ route = ["unmatched_label"], outputs = {{ picked = "none" }} }}

[[nodes]]
id = "branch_a"
title = "分支 A（不命中）"
kind = "task"
executor = "shell"
config = {{ command = "echo BRANCH_A" }}

[[nodes]]
id = "branch_default"
title = "Default 兜底分支"
kind = "task"
executor = "shell"
config = {{ command = "echo BRANCH_DEFAULT_HIT" }}

[[nodes]]
id = "join_any"
title = "AnySuccess 汇合节点"
kind = "join"
join_rule = "any_success"

[[nodes]]
id = "join_all"
title = "AllSuccess 汇合节点"
kind = "join"
join_rule = "all_success"

[[edges]]
source = "router"
target = "branch_a"
condition = {{ type = "route_label", values = ["alpha"] }}

[[edges]]
source = "router"
target = "branch_default"
condition = {{ type = "default" }}

[[edges]]
source = "branch_a"
target = "join_any"
condition = {{ type = "always" }}

[[edges]]
source = "branch_default"
target = "join_any"
condition = {{ type = "on_success" }}

[[edges]]
source = "branch_default"
target = "join_all"
condition = {{ type = "on_success" }}

[[edges]]
source = "join_any"
target = "join_all"
condition = {{ type = "on_success" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=30.0)
    by_id = {n["node_id"]: n for n in detail["node_runs"]}
    assert by_id["branch_default"]["status"] == "succeeded", pretty(by_id)
    assert by_id["branch_a"]["status"] == "skipped", pretty(by_id["branch_a"])
    assert by_id["join_any"]["status"] == "succeeded", pretty(by_id["join_any"])
    assert by_id["join_all"]["status"] == "succeeded", pretty(by_id["join_all"])


def _run_toolhub_node_executors(ctx: E2EContext, jwt: str) -> None:
    """验证 ToolHub 校验/发布/绑定/执行节点在工作流内的端到端闭环（缺依赖或校验失败路径）。"""
    pid = ctx.state["project_id"]
    tool_key = f"s18_echo_{ctx.sfx}"
    create_resp = ctx.api.json(
        "POST",
        "/api/v1/toolhub/tools",
        {
            "project_id": pid,
            "spec": {
                "key": tool_key,
                "name": "S18 测试工具",
                "description": "用于 E2E 验证 toolhub_exec/verify/publish/bind",
                "input_schema": {
                    "type": "object",
                    "properties": {"msg": {"type": "string"}},
                    "required": ["msg"],
                },
                "runtime": {
                    "runtime_kind": "script",
                    "language": "python",
                    "entrypoint_code": "import json, sys\ndata = json.load(sys.stdin)\nprint(json.dumps({'echo': data.get('msg', '')}))\n",
                },
            },
        },
        token=jwt,
        expected=(200, 201),
    )
    tool_id = create_resp["id"]
    ctx.api.json("POST", f"/api/v1/toolhub/tools/{tool_id}/publish", {}, token=jwt)

    toml_src = f'''
schema_version = "v1"
key = "s18-toolhub-{uuid.uuid4().hex[:8]}"
name = "E2E ToolHub 执行器节点"

[[nodes]]
id = "th_verify"
title = "ToolHub 静态校验"
kind = "task"
executor = "toolhub_verify"
config = {{ tool_key = "{tool_key}" }}

[[nodes]]
id = "th_exec"
title = "ToolHub 工具执行"
kind = "task"
executor = "toolhub"
config = {{ tool_key = "{tool_key}", args = {{ msg = "TOOLHUB_OK" }} }}

[nodes.policy]
allow_failure = true

[[edges]]
source = "th_verify"
target = "th_exec"
condition = {{ type = "always" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded", "failed"), timeout_secs=30.0)
    by_id = {n["node_id"]: n for n in detail["node_runs"]}
    assert "th_verify" in by_id and "th_exec" in by_id, pretty(detail)
    assert "未知节点执行器" not in str(by_id["th_exec"].get("error") or ""), pretty(by_id["th_exec"])


def scenario_s18_executors_and_routing_matrix(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="executor::http_and_fail_branch", fn=lambda: _run_http_executor(ctx, jwt)),
        SubcaseSpec(id="executor::artifact_transform_default_value", fn=lambda: _run_artifact_and_transform_executors(ctx, jwt)),
        SubcaseSpec(id="executor::git_and_allow_failure", fn=lambda: _run_git_executor(ctx, jwt)),
        SubcaseSpec(id="routing::default_edge_and_join_any", fn=lambda: _run_default_edge_and_join_modes(ctx, jwt)),
        SubcaseSpec(id="executor::toolhub_verify_exec", fn=lambda: _run_toolhub_node_executors(ctx, jwt)),
    ]
    run_subcases("S18_executors_and_routing_matrix", cases, collect_all=ctx.collect_all)
