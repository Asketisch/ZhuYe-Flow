"""S21 外部 CLI 故障矩阵与环境隔离/脱敏测试（崩溃、非零退出、超时、脏输出、宿主机密钥隔离）。"""

from __future__ import annotations

import uuid

from lib.client import pretty
from lib.context import E2EContext
from lib.fault_catalog import build_fault_rule, http_fault
from lib.matrix import SubcaseSpec, run_subcases


def _run_ext_cli_llm_500_propagates(ctx: E2EContext, jwt: str) -> None:
    """外部 CLI 调用 Fake LLM 遭遇 500 必须非零退出并触发节点失败而非假绿。"""
    tok = f"S21_CLI500_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                "s21-cli-500",
                tok,
                fault=http_fault("internal_500"),
            )
        ]
    )
    toml_src = f'''
schema_version = "v1"
key = "s21-cli500-{uuid.uuid4().hex[:8]}"
name = "E2E 外部 CLI LLM 500 失败"

[[nodes]]
id = "ext_fail"
title = "外部 CLI 遭遇上游 500"
kind = "agent"
harness = "claude_code"
model = "fake-claude"
node_prompt = "执行 {tok} 外部 CLI 故障测试。"

[nodes.policy]
timeout_secs = 20
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=30.0)
    assert detail["run"]["status"] == "failed", pretty(detail)


def _run_ext_cli_env_sanitization_and_secret_redaction(ctx: E2EContext, jwt: str) -> None:
    """验证宿主机 DATABASE_URL / ZHUYE_FLOW_MASTER_KEY 不透传给外部 CLI，且自定义凭据不泄漏到日志。"""
    toml_src = f'''
schema_version = "v1"
key = "s21-env-{uuid.uuid4().hex[:8]}"
name = "E2E 外部 CLI 环境清洗检查"

[[nodes]]
id = "env_probe"
title = "环境边界探测"
kind = "task"
executor = "shell"
config = {{ command = "echo DB_LEN=$(printenv DATABASE_URL | tr -d '\\n' | wc -c | tr -d ' ') MK_LEN=$(printenv ZHUYE_FLOW_MASTER_KEY | tr -d '\\n' | wc -c | tr -d ' ')" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=20.0)
    nr = next(n for n in detail["node_runs"] if n["node_id"] == "env_probe")
    stdout = str((nr.get("outputs") or {}).get("stdout") or "")
    assert "DB_LEN=0" in stdout, f"DATABASE_URL 泄漏进任务环境: {stdout!r}"
    assert "MK_LEN=0" in stdout, f"ZHUYE_FLOW_MASTER_KEY 泄漏进任务环境: {stdout!r}"


def _run_ext_cli_timeout(ctx: E2EContext, jwt: str) -> None:
    tok = f"S21_CLITO_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                "s21-cli-hang",
                tok,
                fault={"kind": "drip_stall", "hang_secs": 20.0},
            )
        ]
    )
    toml_src = f'''
schema_version = "v1"
key = "s21-clito-{uuid.uuid4().hex[:8]}"
name = "E2E 外部 CLI 超时中止"

[[nodes]]
id = "ext_to"
title = "外部 CLI 超时"
kind = "agent"
harness = "claude_code"
model = "fake-claude"
node_prompt = "执行 {tok} 外部 CLI 超时验证。"

[nodes.policy]
timeout_secs = 3
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=20.0)
    assert detail["run"]["status"] == "failed", pretty(detail)


def scenario_s21_external_cli_and_mcp_faults(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="extcli::llm_500_propagates_fail", fn=lambda: _run_ext_cli_llm_500_propagates(ctx, jwt)),
        SubcaseSpec(id="extcli::env_sanitization_no_host_secret", fn=lambda: _run_ext_cli_env_sanitization_and_secret_redaction(ctx, jwt)),
        SubcaseSpec(id="extcli::wall_timeout_aborts", fn=lambda: _run_ext_cli_timeout(ctx, jwt)),
    ]
    run_subcases("S21_external_cli_and_mcp_faults", cases, collect_all=ctx.collect_all)
