"""S16 多凭据池冷却、故障转移（Failover）与 OpenAI Responses API 端到端验证。

使用独立的 `zhuye-flow exec` 子进程（搭配隔离 `$ZHUYE_HOME/config.toml`），
彻底避免与主 `run_e2e.sh` Worker 竞态抢占 Run，从而 100% 确定性地验证：
- GAP-3 守卫：当进程环境同时存在 `OPENAI_BASE_URL` 时，不应覆盖 `config.toml` 中 `openai` 多凭据池；
- 主 Key 401 → 按 `auth_fingerprint` 精确切换至备用 Key-B 且零明文泄漏；
- OpenAI Responses API（`responses_api = true` → `/v1/responses`）真实流式往返与流内错误重置恢复。
"""

from __future__ import annotations

import hashlib
import os
import subprocess
import uuid
from pathlib import Path

from lib.context import E2EContext
from lib.fault_catalog import build_fault_rule, http_fault
from lib.matrix import SubcaseSpec, run_subcases

KEY_BAD = "sk-e2e-pool-bad-key-0001"
KEY_GOOD = "sk-e2e-pool-good-key-0002"
FP_BAD = hashlib.sha256(KEY_BAD.encode("utf-8")).hexdigest()[:8]
FP_GOOD = hashlib.sha256(KEY_GOOD.encode("utf-8")).hexdigest()[:8]


def _run_exec_isolated(
    ctx: E2EContext,
    tag: str,
    config_toml: str,
    workflow_toml: str,
    *,
    with_env_base_url: bool = False,
) -> subprocess.CompletedProcess[str]:
    base = Path(ctx.args.workdir) / f"s16_{tag}_{uuid.uuid4().hex[:6]}"
    zh_dir = base / "zhuye_home"
    ws_dir = base / "workspaces"
    zh_dir.mkdir(parents=True, exist_ok=True)
    ws_dir.mkdir(parents=True, exist_ok=True)
    (zh_dir / "config.toml").write_text(config_toml, encoding="utf-8")
    wf_file = base / "workflow.toml"
    wf_file.write_text(workflow_toml, encoding="utf-8")

    env = os.environ.copy()
    env["ZHUYE_HOME"] = str(zh_dir)
    if not with_env_base_url:
        for k in ("OPENAI_BASE_URL", "OPENAI_API_KEY", "ANTHROPIC_BASE_URL", "ANTHROPIC_API_KEY"):
            env.pop(k, None)

    return subprocess.run(
        [
            ctx.args.zhuye_flow_bin,
            "exec",
            str(wf_file),
            "--database-url",
            ctx.args.database_url,
            "--artifacts-dir",
            str(Path(ctx.args.workdir) / "artifacts"),
            "--workspace-dir",
            str(ws_dir),
        ],
        env=env,
        text=True,
        capture_output=True,
        timeout=45,
    )


def _run_pool_failover_with_env_present(ctx: E2EContext) -> None:
    """验证即使进程存在 OPENAI_BASE_URL，config.toml 同名 `openai` 多凭据池仍不被覆盖（GAP-3）。"""
    fake = ctx.args.fake_llm_url
    cfg = f'''
version = 2

[active]
group = "openai"

[[model_group]]
id = "openai"
endpoint = "openai"
model = "fake-pool-model"

[[model_group.credentials]]
label = "primary-bad"
api_key = "{KEY_BAD}"
base_url = "{fake}/v1"
weight = 10

[[model_group.credentials]]
label = "backup-good"
api_key = "{KEY_GOOD}"
base_url = "{fake}/v1"
weight = 1
'''
    tok = f"S16_POOL_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                "s16-bad-401",
                tok,
                endpoint="openai",
                api_key_match=KEY_BAD,
                fault=http_fault("auth_401"),
                priority=80,
            ),
            build_fault_rule(
                "s16-good-ok",
                tok,
                endpoint="openai",
                api_key_match=KEY_GOOD,
                steps=[
                    {
                        "tool_calls": [
                            {
                                "id": "call_pool_ok",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "failover to key B succeeded"},
                            }
                        ]
                    },
                    {"text": "FAILOVER_POOL_OK"},
                ],
                priority=70,
            ),
        ]
    )
    wf_toml = f'''
schema_version = "v1"
key = "s16-pool-{uuid.uuid4().hex[:8]}"
name = "E2E 多凭据池故障转移"

[[nodes]]
id = "pool_node"
title = "多凭据切换节点"
kind = "agent"
harness = "zhuye"
model = "openai/fake-pool-model"
node_prompt = "执行 {tok} 多凭据切换验证。"

[nodes.policy]
timeout_secs = 25
'''
    proc = _run_exec_isolated(ctx, "pool", cfg, wf_toml, with_env_base_url=True)
    assert proc.returncode == 0, (
        f"多凭据池 Failover 失败（code={proc.returncode}）:\nstdout={proc.stdout[-800:]}\nstderr={proc.stderr[-800:]}"
    )
    reqs = ctx.get_fake_requests()
    fps = [r["auth_fingerprint"] for r in reqs]
    assert FP_BAD in fps and FP_GOOD in fps, f"未观测到 bad->good 凭据切换（疑似 GAP-3 未修）: fps={fps}"
    ctx.assert_no_secret_leak([KEY_BAD, KEY_GOOD], [proc.stdout, proc.stderr, reqs], "S16/pool")


def _run_responses_api_e2e_wire(ctx: E2EContext) -> None:
    """验证 /v1/responses 协议通过 ZhuYeNativeHarness 的流内错误恢复与正常工具闭环。"""
    fake = ctx.args.fake_llm_url
    cfg = f'''
version = 2

[active]
group = "oa_resp"

[[model_group]]
id = "oa_resp"
endpoint = "openai"
responses_api = true
api_key = "sk-e2e-resp-key"
base_url = "{fake}/v1"
model = "fake-resp-model"
'''
    tok = f"S16_RESP_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                "s16-resp-ise",
                tok,
                endpoint="responses",
                faults=[
                    {
                        "kind": "in_stream_error",
                        "after_text": "HALF_RESP_",
                        "error_type": "server_error",
                        "code": "server_error",
                        "message": "temporary responses failure",
                    }
                ],
                steps=[
                    {
                        "tool_calls": [
                            {
                                "id": "call_resp_ok",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "responses recovered"},
                            }
                        ]
                    },
                    {"text": "RESPONSES_E2E_OK"},
                ],
            )
        ]
    )
    wf_toml = f'''
schema_version = "v1"
key = "s16-resp-{uuid.uuid4().hex[:8]}"
name = "E2E OpenAI Responses API"

[[nodes]]
id = "resp_node"
title = "Responses 协议节点"
kind = "agent"
harness = "zhuye"
model = "oa_resp/fake-resp-model"
node_prompt = "执行 {tok} Responses 流式工具与流内错误恢复验证。"

[nodes.policy]
timeout_secs = 25
'''
    proc = _run_exec_isolated(ctx, "resp", cfg, wf_toml, with_env_base_url=False)
    reqs = ctx.get_fake_requests()
    assert any(r["endpoint"] == "responses" for r in reqs), (
        f"未打到 /v1/responses: reqs={reqs}\nstdout={proc.stdout[-800:]}\nstderr={proc.stderr[-800:]}"
    )
    assert proc.returncode == 0, f"Responses E2E 失败:\nstdout={proc.stdout[-800:]}\nstderr={proc.stderr[-800:]}"


def scenario_s16_llm_failover_and_retry(ctx: E2EContext) -> None:
    cases = [
        SubcaseSpec(id="failover::multi_credential_pool_401", fn=lambda: _run_pool_failover_with_env_present(ctx)),
        SubcaseSpec(id="protocol::openai_responses_in_stream_error", fn=lambda: _run_responses_api_e2e_wire(ctx)),
    ]
    run_subcases("S16_llm_failover_and_retry", cases, collect_all=ctx.collect_all)
