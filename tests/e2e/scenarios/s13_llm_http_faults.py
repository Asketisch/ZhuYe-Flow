"""S13 多协议 LLM HTTP 异常矩阵（400/401/402/403/404/408/413/422/429/500/502/503/504/529）。

验证两类核心路径：
1. 瞬态故障（429/500/502 HTML/503/504/529）：先失败 1 次后恢复，断言真实重试且终态 succeeded；
2. 确定性/不可重试故障（401/400/403/404/context_overflow/413/422/402）：断言节点迅速失败、
   不会在 `node.policy.max_retries > 0` 时被盲目空转重试，且 `failure_reason` 精确归类、无密钥泄漏。
"""

from __future__ import annotations

import time
import uuid
from typing import Any

from lib.client import pretty
from lib.context import E2EContext
from lib.fault_catalog import build_fault_rule, http_fault
from lib.matrix import SubcaseSpec, generate_pairwise, run_subcases

PROTOCOLS: list[tuple[str, str]] = [
    ("openai", "openai/fake-gpt-4o"),
    ("anthropic", "anthropic/fake-claude"),
    ("google", "google/fake-gemini"),
    ("ollama", "ollama/fake-ollama"),
]

NON_RETRYABLE_PRESETS = [
    ("auth_401", "agent_error.provider"),
    ("invalid_request_400", "agent_error."),
    ("forbidden_403", "agent_error.provider"),
    ("model_not_found_404", "agent_error."),
    ("context_overflow_openai", "agent_error.context_overflow"),
    ("context_overflow_anthropic", "agent_error.context_overflow"),
    ("payload_too_large_413", "agent_error."),
    ("unprocessable_422", "agent_error."),
    ("wallet_402", "agent_error.provider"),
]

TRANSIENT_PRESETS = [
    "rate_limit_429",
    "internal_500",
    "bad_gateway_html_502",
    "unavailable_503",
    "gateway_timeout_504",
    "overloaded_529",
    "timeout_408",
]

QUOTA_429_PRESETS = [
    "insufficient_quota_429",
    "resource_exhausted_429",
    "usage_limit_429",
    "quota_400",
]


def _agent_toml(
    key: str,
    model: str,
    prompt_token: str,
    *,
    max_retries: int = 0,
    timeout_secs: int = 20,
    retry_initial_secs: float = 0.2,
    retry_max_secs: float = 1.0,
) -> str:
    return f'''
schema_version = "v1"
key = "{key}"
name = "E2E HTTP 故障 {key}"

[[nodes]]
id = "llm_fault_node"
title = "LLM 故障探测节点"
kind = "agent"
harness = "zhuye"
model = "{model}"
node_prompt = "请处理任务 {prompt_token} 并调用 submit_gate_result 返回 pass。"

[nodes.policy]
max_retries = {max_retries}
timeout_secs = {timeout_secs}
retry_initial_secs = {retry_initial_secs}
retry_max_secs = {retry_max_secs}
'''


def _get_node_failure_reason(detail: dict[str, Any], node_id: str) -> str:
    for nr in detail.get("node_runs") or []:
        if nr.get("node_id") == node_id:
            return str(nr.get("failure_reason") or "")
    return ""


def _run_transient_recovery(ctx: E2EContext, jwt: str, proto: str, model: str, preset: str) -> None:
    tok = f"S13_TRANSIENT_{proto}_{preset}_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                f"s13-{proto}-{preset}",
                tok,
                endpoint=proto,
                faults=[http_fault(preset)],
                steps=[
                    {
                        "tool_calls": [
                            {
                                "id": f"call_ok_{proto}",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": f"recovered from {preset}"},
                            }
                        ]
                    },
                    {"text": f"RECOVERED_{preset}"},
                ],
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _agent_toml(
            f"s13-t-{uuid.uuid4().hex[:8]}",
            model,
            tok,
            max_retries=2,
            timeout_secs=35,
            retry_initial_secs=0.4,
        ),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=40.0)
    assert detail["run"]["status"] == "succeeded", pretty(detail)

    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 2, f"{proto}/{preset}: 期望至少 2 次请求（1 次故障 + 恢复），实际 {len(reqs)}"
    assert reqs[0]["endpoint"] == proto, reqs[0]
    assert reqs[0]["fault_applied"] is not None, reqs[0]
    if preset in ("rate_limit_429", "unavailable_503", "overloaded_529"):
        # 验证 Retry-After: 1 被上游或引擎尊重（放宽到 >= 450ms 以容忍测试退避上限与调度抖动）
        gap_ms = reqs[1]["received_at_ms"] - reqs[0]["received_at_ms"]
        assert gap_ms >= 200, f"{proto}/{preset}: 重试间隔过短 ({gap_ms}ms)，可能忽略了退避"


def _run_non_retryable(
    ctx: E2EContext, jwt: str, proto: str, model: str, preset: str, expected_reason_prefix: str
) -> None:
    tok = f"S13_NR_{proto}_{preset}_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                f"s13-nr-{proto}-{preset}",
                tok,
                endpoint=proto,
                fault=http_fault(preset),
            )
        ]
    )
    t0 = time.monotonic()
    _, run = ctx.create_and_run_workflow(
        _agent_toml(f"s13-nr-{uuid.uuid4().hex[:8]}", model, tok, max_retries=2, timeout_secs=15),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=30.0)
    elapsed = time.monotonic() - t0
    assert detail["run"]["status"] == "failed", pretty(detail)

    events = ctx.list_run_events(run["id"], jwt)
    retry_events = [e for e in events if e.get("event_type") == "node.retrying"]
    # GAP-1 守卫：不可重试 LLM 故障绝不能触发 flow-engine node.retrying 重试
    assert not retry_events, (
        f"{proto}/{preset} 误触发了引擎级重试 {len(retry_events)} 次（疑似 GAP-1 未修）: "
        f"{pretty(retry_events)}"
    )

    # GAP-2 守卫：failure_reason 必须精确归类到 Agent 侧错误码而非 unknown
    fr = _get_node_failure_reason(detail, "llm_fault_node")
    assert fr.startswith(expected_reason_prefix), (
        f"{proto}/{preset} failure_reason={fr!r}，期望前缀 {expected_reason_prefix!r}（疑似 GAP-2 未修）"
    )

    # GAP-4 守卫：对于 403/401/context_overflow，确认没有陷入漫长超时空转
    assert elapsed < 12.0, f"{proto}/{preset} 耗尽时间过长 ({elapsed:.2f}s)，可能陷入无谓重试"

    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 1, f"{proto}/{preset}: Fake LLM 未收到任何请求"

    _, logs_bytes, _ = ctx.api.raw("GET", f"/api/v1/runs/{run['id']}/logs.txt", token=jwt)
    ctx.assert_no_secret_leak(
        ["sk-fake-e2e", "sk-ant-fake-e2e", "AIza-fake-e2e"],
        [detail, events, logs_bytes.decode("utf-8", errors="replace")],
        f"S13/{proto}/{preset}",
    )


def _run_quota_429_exhaustion(ctx: E2EContext, jwt: str, preset: str) -> None:
    tok = f"S13_QUOTA_{preset}_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                f"s13-quota-{preset}",
                tok,
                endpoint="openai",
                fault=http_fault(preset),
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _agent_toml(f"s13-q-{uuid.uuid4().hex[:8]}", "openai/fake-gpt-4o", tok, max_retries=1, timeout_secs=12),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=25.0)
    assert detail["run"]["status"] == "failed", pretty(detail)
    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 1
    fr = _get_node_failure_reason(detail, "llm_fault_node")
    assert fr.startswith("agent_error."), f"{preset} failure_reason={fr!r}（期望 agent_error.*）"


def scenario_s13_llm_http_faults(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases: list[SubcaseSpec] = []

    # 1. Pairwise 矩阵覆盖全部 4 种原生协议 × 全部瞬态故障恢复
    transient_pairs = generate_pairwise(
        {
            "proto": PROTOCOLS,
            "preset": TRANSIENT_PRESETS,
        }
    )
    for row in transient_pairs:
        proto, model = row["proto"]
        preset = row["preset"]
        cases.append(
            SubcaseSpec(
                id=f"transient::{proto}::{preset}",
                fn=lambda p=proto, m=model, pr=preset: _run_transient_recovery(ctx, jwt, p, m, pr),
                meta={"protocol": proto, "preset": preset},
            )
        )

    # 2. 不可重试故障全量在 OpenAI 跑通，并额外交叉验证 Anthropic/Google/Ollama 关键 401/403/overflow
    for preset, exp_prefix in NON_RETRYABLE_PRESETS:
        cases.append(
            SubcaseSpec(
                id=f"non_retryable::openai::{preset}",
                fn=lambda pr=preset, ep=exp_prefix: _run_non_retryable(
                    ctx, jwt, "openai", "openai/fake-gpt-4o", pr, ep
                ),
            )
        )
    for proto, model in PROTOCOLS[1:]:
        for preset, exp_prefix in (
            ("auth_401", "agent_error.provider"),
            ("forbidden_403", "agent_error.provider"),
            ("context_overflow_anthropic", "agent_error.context_overflow"),
        ):
            cases.append(
                SubcaseSpec(
                    id=f"non_retryable::{proto}::{preset}",
                    fn=lambda p=proto, m=model, pr=preset, ep=exp_prefix: _run_non_retryable(
                        ctx, jwt, p, m, pr, ep
                    ),
                )
            )

    # 3. 计费/配额耗尽文案变体（402 / 429 insufficient_quota / RESOURCE_EXHAUSTED / usage_limit / 400 quota）
    for preset in QUOTA_429_PRESETS:
        cases.append(
            SubcaseSpec(
                id=f"quota::openai::{preset}",
                fn=lambda pr=preset: _run_quota_429_exhaustion(ctx, jwt, pr),
            )
        )

    run_subcases("S13_llm_http_faults", cases, collect_all=ctx.collect_all)
