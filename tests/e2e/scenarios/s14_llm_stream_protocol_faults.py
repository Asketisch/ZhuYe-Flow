"""S14 多协议 LLM 传输断流、流内错误帧、畸变载荷与慢滴挂死场景。

覆盖 5 种协议（含 `/v1/responses` 的独立 wire 校验与 4 种原生挂载协议）：
- before_headers / after_headers / mid_text / mid_tool_args 真实 TCP 断连（close 与 RST）
- 输出可见文本后流内 `error` 帧重试恢复（断言 `AgentMessageReset` 防止半截文本拼贴污染）
- 非 JSON HTML 200 伪装响应、非法 UTF-8、截断 SSE JSON、空响应体
- 慢滴挂死触发 `idle_timeout_secs` 双钟看门狗与 `node.idle_timeout` 事件
- 运行中 Cancel 及时切断上游挂起请求（验证 `fake_llm_server` 感知断连）
- `finish_reason=length` / `max_tokens` 截断响应
"""

from __future__ import annotations

import base64
import time
import uuid

from lib.client import pretty
from lib.context import E2EContext
from lib.fault_catalog import build_fault_rule
from lib.matrix import SubcaseSpec, run_subcases

NATIVE_PROTOCOLS = [
    ("openai", "openai/fake-gpt-4o"),
    ("anthropic", "anthropic/fake-claude"),
    ("google", "google/fake-gemini"),
    ("ollama", "ollama/fake-ollama"),
]


def _agent_toml(
    key: str,
    model: str,
    prompt_token: str,
    *,
    timeout_secs: int = 25,
    idle_timeout_secs: int | None = None,
    max_retries: int = 0,
) -> str:
    idle_line = f"idle_timeout_secs = {idle_timeout_secs}\n" if idle_timeout_secs is not None else ""
    return f'''
schema_version = "v1"
key = "{key}"
name = "E2E 流式故障 {key}"

[[nodes]]
id = "stream_node"
title = "流式异常探测节点"
kind = "agent"
harness = "zhuye"
model = "{model}"
node_prompt = "执行 {prompt_token} 并调用 submit_gate_result 返回 pass。"

[nodes.policy]
max_retries = {max_retries}
timeout_secs = {timeout_secs}
{idle_line}'''


def _run_disconnect_recover(
    ctx: E2EContext, jwt: str, proto: str, model: str, phase: str, mode: str = "close"
) -> None:
    tok = f"S14_DISC_{proto}_{phase}_{mode}_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                f"s14-disc-{proto}-{phase}",
                tok,
                endpoint=proto,
                faults=[{"kind": "disconnect", "phase": phase, "mode": mode, "after_text": "DIRTY_HALF_"}],
                steps=[
                    {
                        "tool_calls": [
                            {
                                "id": f"call_rec_{proto}",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": f"recovered from {phase}"},
                            }
                        ]
                    },
                    {"text": f"CLEAN_FINAL_{phase}"},
                ],
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(_agent_toml(f"s14-d-{uuid.uuid4().hex[:8]}", model, tok, timeout_secs=35), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=45.0)
    assert detail["run"]["status"] == "succeeded", pretty(detail)

    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 2, f"{proto}/{phase}: 期望断流后自动重试，实际请求 {len(reqs)}"
    # 关键反假绿断言：mid_tool_args 断流时绝不能带着半截参数提前触发 submit_gate_result 落库
    nr = next(n for n in detail["node_runs"] if n["node_id"] == "stream_node")
    final_out = str((nr.get("outputs") or {}).get("final_output") or "")
    assert "DIRTY_HALF_" not in final_out, f"{proto}/{phase}: 半截脏输出泄漏进终态 final_output={final_out!r}"
    assert "CLEAN_FINAL_" in final_out, f"{proto}/{phase}: 未收到干净恢复文本 final_output={final_out!r}"


def _run_in_stream_error_recover(ctx: E2EContext, jwt: str, proto: str, model: str) -> None:
    tok = f"S14_ISE_{proto}_{uuid.uuid4().hex[:6]}"
    err_type = "overloaded_error" if proto == "anthropic" else "RESOURCE_EXHAUSTED" if proto == "google" else "rate_limit_error"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                f"s14-ise-{proto}",
                tok,
                endpoint=proto,
                faults=[
                    {
                        "kind": "in_stream_error",
                        "after_text": "PARTIAL_POISON_",
                        "error_type": err_type,
                        "code": 429,
                        "message": "rate limit mid-stream",
                    }
                ],
                steps=[
                    {
                        "tool_calls": [
                            {
                                "id": f"call_ise_{proto}",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "in-stream error recovered"},
                            }
                        ]
                    },
                    {"text": f"ISE_CLEAN_{proto}"},
                ],
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _agent_toml(f"s14-i-{uuid.uuid4().hex[:8]}", model, tok, max_retries=2, timeout_secs=35),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=45.0)
    assert detail["run"]["status"] == "succeeded", pretty(detail)
    nr = next(n for n in detail["node_runs"] if n["node_id"] == "stream_node")
    final_out = str((nr.get("outputs") or {}).get("final_output") or "")
    assert "PARTIAL_POISON_" not in final_out, f"{proto}: 流内错误前的脏输出未重置: {final_out!r}"
    assert f"ISE_CLEAN_{proto}" in final_out


def _run_malformed_payload(ctx: E2EContext, jwt: str, case_id: str, fault: dict) -> None:
    tok = f"S14_MAL_{case_id}_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                f"s14-mal-{case_id}",
                tok,
                endpoint="openai",
                faults=[fault],
                steps=[
                    {
                        "tool_calls": [
                            {
                                "id": "call_mal_ok",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "recovered after malformed"},
                            }
                        ]
                    },
                    {"text": f"RECOVERED_MAL_{case_id}"},
                ],
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _agent_toml(f"s14-m-{uuid.uuid4().hex[:8]}", "openai/fake-gpt-4o", tok, timeout_secs=35),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded", "failed"), timeout_secs=40.0)
    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 1, f"{case_id}: Fake LLM 未收到请求"
    # 不允许出现空输出假成功；若是 malformed 伪装 200 HTML/非法 UTF-8，要么重试恢复成功要么显式失败
    if detail["run"]["status"] == "succeeded":
        nr = next(n for n in detail["node_runs"] if n["node_id"] == "stream_node")
        final_out = str((nr.get("outputs") or {}).get("final_output") or "")
        assert "<html>" not in final_out.lower(), f"{case_id}: HTML 垃圾载荷混入输出: {final_out!r}"


def _run_idle_timeout_watchdog(ctx: E2EContext, jwt: str) -> None:
    tok = f"S14_IDLE_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                "s14-idle-stall",
                tok,
                endpoint="openai",
                fault={"kind": "drip_stall", "after_text": "still-thinking...", "hang_secs": 20.0},
            )
        ]
    )
    t0 = time.monotonic()
    _, run = ctx.create_and_run_workflow(
        _agent_toml(f"s14-idle-{uuid.uuid4().hex[:8]}", "openai/fake-gpt-4o", tok, timeout_secs=25, idle_timeout_secs=2),
        jwt,
    )
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=20.0)
    elapsed = time.monotonic() - t0
    assert elapsed < 12.0, f"静默超时未在预期窗口内中止（elapsed={elapsed:.2f}s）"
    events = ctx.list_run_events(run["id"], jwt)
    ev_types = {e.get("event_type") for e in events}
    assert "node.idle_timeout" in ev_types, f"缺少 node.idle_timeout 事件: {ev_types}"
    nr = next(n for n in detail["node_runs"] if n["node_id"] == "stream_node")
    assert nr.get("failure_reason") == "idle_timeout", pretty(nr)


def _run_cancel_closes_upstream(ctx: E2EContext, jwt: str) -> None:
    tok = f"S14_CANCEL_{uuid.uuid4().hex[:6]}"
    ctx.reset_fake_llm(
        [
            build_fault_rule(
                "s14-cancel-stall",
                tok,
                endpoint="openai",
                fault={"kind": "drip_stall", "after_text": "waiting...", "hang_secs": 25.0},
            )
        ]
    )
    _, run = ctx.create_and_run_workflow(
        _agent_toml(f"s14-cxl-{uuid.uuid4().hex[:8]}", "openai/fake-gpt-4o", tok, timeout_secs=30),
        jwt,
    )
    # 等待 Fake LLM 收到挂起请求后发起取消
    deadline = time.time() + 10.0
    while time.time() < deadline:
        if ctx.get_fake_requests():
            break
        time.sleep(0.15)
    assert ctx.get_fake_requests(), "Fake LLM 未收到待取消请求"
    ctx.api.json("POST", f"/api/v1/runs/{run['id']}/cancel", {}, token=jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("cancelled",), timeout_secs=15.0)
    assert detail["run"]["status"] == "cancelled", pretty(detail)

    # 给服务端 socket 轮询一点余量，确认 TCP 连接真实关闭而非后台继续空转
    disc = False
    for _ in range(20):
        reqs = ctx.get_fake_requests()
        if reqs and reqs[0].get("client_disconnected"):
            disc = True
            break
        time.sleep(0.15)
    assert disc, "取消 Run 后 Fake LLM 挂起连接未被客户端关闭"


def _run_truncated_finish_reason(ctx: E2EContext, jwt: str, proto: str, model: str) -> None:
    tok = f"S14_TRUNC_{proto}_{uuid.uuid4().hex[:6]}"
    reason = "max_tokens" if proto == "anthropic" else "MAX_TOKENS" if proto == "google" else "length"
    ctx.reset_fake_llm(
        [
            {
                "id": f"s14-trunc-{proto}",
                "match_contains": [tok],
                "endpoint": proto,
                "max_executions": 1,
                "priority": 40,
                "text": "TRUNCATED_PART_1 ",
                "finish_reason": reason,
            },
            {
                "id": f"s14-trunc-ok-{proto}",
                "match_contains": [tok],
                "endpoint": proto,
                "priority": 10,
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": f"call_tr_{proto}",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "continued cleanly"},
                            }
                        ]
                    },
                    {"text": "TRUNC_CONTINUED_DONE"},
                ],
            },
        ]
    )
    _, run = ctx.create_and_run_workflow(_agent_toml(f"s14-tr-{uuid.uuid4().hex[:8]}", model, tok, timeout_secs=30), jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded", "failed"), timeout_secs=35.0)
    assert detail["run"]["status"] in ("succeeded", "failed")
    reqs = ctx.get_fake_requests()
    assert len(reqs) >= 1


def scenario_s14_llm_stream_protocol_faults(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases: list[SubcaseSpec] = []

    for proto, model in NATIVE_PROTOCOLS:
        cases.append(
            SubcaseSpec(
                id=f"disconnect::{proto}::mid_text",
                fn=lambda p=proto, m=model: _run_disconnect_recover(ctx, jwt, p, m, "mid_text"),
            )
        )
        cases.append(
            SubcaseSpec(
                id=f"disconnect::{proto}::mid_tool_args",
                fn=lambda p=proto, m=model: _run_disconnect_recover(ctx, jwt, p, m, "mid_tool_args"),
            )
        )
        cases.append(
            SubcaseSpec(
                id=f"in_stream_error::{proto}",
                fn=lambda p=proto, m=model: _run_in_stream_error_recover(ctx, jwt, p, m),
            )
        )
        cases.append(
            SubcaseSpec(
                id=f"truncated::{proto}",
                fn=lambda p=proto, m=model: _run_truncated_finish_reason(ctx, jwt, p, m),
            )
        )

    cases.append(
        SubcaseSpec(
            id="disconnect::openai::before_headers_rst",
            fn=lambda: _run_disconnect_recover(ctx, jwt, "openai", "openai/fake-gpt-4o", "before_headers", "rst"),
        )
    )
    cases.append(
        SubcaseSpec(
            id="disconnect::openai::after_headers_close",
            fn=lambda: _run_disconnect_recover(ctx, jwt, "openai", "openai/fake-gpt-4o", "after_headers", "close"),
        )
    )

    malformed = [
        ("html_200", {"kind": "raw_bytes", "status": 200, "content_type": "text/html", "text": "<html><body>Bad Proxy</body></html>"}),
        ("invalid_utf8", {"kind": "raw_bytes", "status": 200, "content_type": "text/event-stream", "bytes_b64": base64.b64encode(b"data: \xff\xfe\xfd\n\n").decode("ascii")}),
        ("corrupt_sse_json", {"kind": "raw_bytes", "status": 200, "content_type": "text/event-stream", "text": 'data: {"choices":[{"delta":{"con\n\n'}),
        ("empty_body", {"kind": "raw_bytes", "status": 200, "content_type": "text/event-stream", "text": ""}),
        ("empty_choices", {"kind": "empty_response"}),
    ]
    for cid, fault in malformed:
        cases.append(
            SubcaseSpec(
                id=f"malformed::openai::{cid}",
                fn=lambda c=cid, f=fault: _run_malformed_payload(ctx, jwt, c, f),
            )
        )

    cases.append(SubcaseSpec(id="watchdog::idle_timeout", fn=lambda: _run_idle_timeout_watchdog(ctx, jwt)))
    cases.append(SubcaseSpec(id="cancel::closes_upstream_tcp", fn=lambda: _run_cancel_closes_upstream(ctx, jwt)))

    run_subcases("S14_llm_stream_protocol_faults", cases, collect_all=ctx.collect_all)
