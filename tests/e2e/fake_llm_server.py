#!/usr/bin/env python3
"""
ZhuYe-Flow 可编程伪装 LLM HTTP 服务（零外部依赖，仅用 Python 标准库）。

支持多协议网关形态，可用于驱动 `ZhuYeNativeHarness` 与各类外部 CLI 进行全真 HTTP/SSE 端到端测试：
- OpenAI Chat Completions: `POST /v1/chat/completions`, `POST /chat/completions`（SSE 与非流式 JSON）
- OpenAI Responses API:    `POST /v1/responses`, `POST /responses`（SSE 与非流式 JSON）
- OpenAI Models List:      `GET /v1/models`, `GET /models`
- Anthropic Messages API:  `POST /v1/messages`, `POST /messages`（SSE 与非流式 JSON）
- Google Gemini API:       `POST /v1beta/models/{model}:streamGenerateContent` / `:generateContent`, `GET /v1beta/models`
- Ollama Chat / Tags API:  `POST /api/chat`（NDJSON 流与非流式 JSON）、`GET /api/tags`
- 测试控制面端点:
  - `GET  /health`                  健康检查与请求计数
  - `GET  /_mock/requests`          查询捕获到的全部 LLM 请求详情（支持 `?since=N`；密钥仅存 SHA-256 指纹）
  - `POST /_mock/reset`             清空请求历史与计数器（可选 `"clear_rules": true`）
  - `GET  /_mock/scenario`          查看当前脚本化规则列表
  - `POST /_mock/scenario`          动态替换或追加响应规则（`"mode": "replace" | "append"`）
  - `POST /_mock/model-list-fault`  为模型清单端点注入故障
  - `ANY  /_mock/http/{code}`       供 HTTP 节点测试的可编程目标端点
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import select
import signal
import socket
import struct
import sys
import threading
import time
import urllib.parse
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

_HERE = Path(__file__).resolve().parent
if str(_HERE) not in sys.path:
    sys.path.insert(0, str(_HERE))

from lib.fault_catalog import build_in_stream_error_frame, resolve_http_fault  # noqa: E402


def _extract_auth_token(headers: dict[str, str]) -> str:
    """从请求头提取认证凭据（仅用于内存匹配与 SHA-256 指纹，严禁明文落盘）。"""
    auth = headers.get("authorization", "")
    if auth.lower().startswith("bearer "):
        return auth[7:].strip()
    if auth.strip():
        return auth.strip()
    for key in ("x-api-key", "x-goog-api-key"):
        val = headers.get(key, "").strip()
        if val:
            return val
    return ""


def _auth_fingerprint(token: str) -> str:
    if not token:
        return "none"
    return hashlib.sha256(token.encode("utf-8")).hexdigest()[:8]


def _extract_text_from_content(content: Any) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        parts: list[str] = []
        for item in content:
            if isinstance(item, str):
                parts.append(item)
            elif isinstance(item, dict):
                typ = item.get("type", "")
                if typ in ("text", "input_text", "output_text"):
                    parts.append(str(item.get("text", "")))
                elif typ == "tool_result":
                    parts.append(_extract_text_from_content(item.get("content", "")))
                elif "text" in item:
                    parts.append(str(item.get("text", "")))
        return "\n".join(p for p in parts if p)
    if content is None:
        return ""
    return json.dumps(content, ensure_ascii=False)


def _is_synthetic_reminder(text: str) -> bool:
    stripped = text.lstrip()
    return stripped.startswith("<system-reminder>") or stripped.startswith("<loop-guard>")


def analyze_conversation(
    endpoint: str,
    payload: dict[str, Any],
    *,
    model_override: str | None = None,
    stream_override: bool | None = None,
) -> dict[str, Any]:
    """统一提取请求中的模型、可用工具、最近用户指令、工具回合数与工具回传结果。"""
    model = str(model_override or payload.get("model") or "fake-gpt-4o")
    stream = bool(payload.get("stream", False)) if stream_override is None else bool(stream_override)

    tool_names: list[str] = []
    for t in payload.get("tools") or []:
        if not isinstance(t, dict):
            continue
        if isinstance(t.get("function"), dict) and t["function"].get("name"):
            tool_names.append(str(t["function"]["name"]))
        elif isinstance(t.get("functionDeclarations"), list):
            for decl in t["functionDeclarations"]:
                if isinstance(decl, dict) and decl.get("name"):
                    tool_names.append(str(decl["name"]))
        elif t.get("name"):
            tool_names.append(str(t["name"]))

    messages = payload.get("messages") or []
    last_user_idx = -1
    last_user_text = ""
    all_parts: list[str] = []
    tool_round = 0
    latest_tool_results: list[str] = []
    called_tools_after_user: list[str] = []

    if endpoint == "anthropic":
        sys_val = payload.get("system")
        if sys_val:
            all_parts.append(_extract_text_from_content(sys_val))
        for idx, msg in enumerate(messages):
            role = msg.get("role", "")
            content = msg.get("content")
            is_tool_result_msg = False
            if role == "user" and isinstance(content, list):
                if all(isinstance(b, dict) and b.get("type") == "tool_result" for b in content if b):
                    is_tool_result_msg = True
            txt = _extract_text_from_content(content)
            if txt:
                all_parts.append(txt)
            if role == "user" and not is_tool_result_msg and not _is_synthetic_reminder(txt):
                last_user_idx = idx
                last_user_text = txt
        for msg in messages[last_user_idx + 1 :] if last_user_idx >= 0 else messages:
            role = msg.get("role", "")
            content = msg.get("content")
            if role == "assistant":
                tool_round += 1
                latest_tool_results.clear()
                if isinstance(content, list):
                    for b in content:
                        if isinstance(b, dict) and b.get("type") == "tool_use" and b.get("name"):
                            called_tools_after_user.append(str(b["name"]))
            elif role == "user" and isinstance(content, list):
                for b in content:
                    if isinstance(b, dict) and b.get("type") == "tool_result":
                        latest_tool_results.append(_extract_text_from_content(b.get("content", "")))
    elif endpoint == "google":
        sys_inst = payload.get("systemInstruction") or payload.get("system_instruction")
        if isinstance(sys_inst, dict):
            sys_txt = _extract_text_from_content(sys_inst.get("parts") or [])
            if sys_txt:
                all_parts.append(sys_txt)
        contents = payload.get("contents") or []
        for idx, item in enumerate(contents):
            if not isinstance(item, dict):
                continue
            role = str(item.get("role") or "user")
            parts = item.get("parts") or []
            has_fr = any(isinstance(p, dict) and "functionResponse" in p for p in parts)
            txt = _extract_text_from_content(parts)
            if txt:
                all_parts.append(txt)
            if role == "user" and not has_fr and not _is_synthetic_reminder(txt):
                last_user_idx = idx
                last_user_text = txt
        tail = contents[last_user_idx + 1 :] if last_user_idx >= 0 else contents
        for item in tail:
            if not isinstance(item, dict):
                continue
            role = str(item.get("role") or "")
            parts = item.get("parts") or []
            if role == "model":
                tool_round += 1
                latest_tool_results.clear()
                for p in parts:
                    fc = p.get("functionCall") if isinstance(p, dict) else None
                    if isinstance(fc, dict) and fc.get("name"):
                        called_tools_after_user.append(str(fc["name"]))
            else:
                for p in parts:
                    fr = p.get("functionResponse") if isinstance(p, dict) else None
                    if isinstance(fr, dict):
                        resp_obj = fr.get("response") or {}
                        latest_tool_results.append(
                            json.dumps(resp_obj, ensure_ascii=False)
                            if not isinstance(resp_obj, str)
                            else resp_obj
                        )
    elif endpoint == "responses":
        inp = payload.get("input")
        if payload.get("instructions"):
            all_parts.append(str(payload["instructions"]))
        if isinstance(inp, str):
            last_user_text = inp
            all_parts.append(inp)
        elif isinstance(inp, list):
            for idx, item in enumerate(inp):
                if not isinstance(item, dict):
                    continue
                ityp = item.get("type", "")
                role = item.get("role", "")
                if ityp == "function_call_output":
                    latest_tool_results.append(str(item.get("output", "")))
                    all_parts.append(str(item.get("output", "")))
                elif ityp == "function_call":
                    tool_round += 1
                    latest_tool_results.clear()
                    if item.get("name"):
                        called_tools_after_user.append(str(item["name"]))
                elif role == "user" or ityp == "message":
                    txt = _extract_text_from_content(item.get("content", ""))
                    if txt:
                        all_parts.append(txt)
                    if role == "user" and not _is_synthetic_reminder(txt):
                        last_user_idx = idx
                        last_user_text = txt
    else:
        # OpenAI Chat Completions & Ollama
        for idx, msg in enumerate(messages):
            if not isinstance(msg, dict):
                continue
            role = msg.get("role", "")
            txt = _extract_text_from_content(msg.get("content"))
            if txt:
                all_parts.append(txt)
            if role == "user" and not _is_synthetic_reminder(txt):
                last_user_idx = idx
                last_user_text = txt
        tail = messages[last_user_idx + 1 :] if last_user_idx >= 0 else messages
        for msg in tail:
            if not isinstance(msg, dict):
                continue
            role = msg.get("role", "")
            if role == "assistant":
                tool_round += 1
                latest_tool_results.clear()
                for tc in msg.get("tool_calls") or []:
                    fn = tc.get("function") if isinstance(tc, dict) else None
                    if isinstance(fn, dict) and fn.get("name"):
                        called_tools_after_user.append(str(fn["name"]))
            elif role == "tool":
                latest_tool_results.append(_extract_text_from_content(msg.get("content")))

    return {
        "endpoint": endpoint,
        "model": model,
        "stream": stream,
        "tool_names": tool_names,
        "last_user_text": last_user_text,
        "full_text": "\n".join(all_parts),
        "tool_round": tool_round,
        "latest_tool_result": "\n".join(latest_tool_results),
        "called_tools_after_user": called_tools_after_user,
    }


class ScenarioEngine:
    """线程安全的伪装 LLM 规则引擎、故障注入调度器与请求记录器。"""

    def __init__(self, initial_rules: list[dict[str, Any]] | None = None) -> None:
        self._lock = threading.Lock()
        self._rules: list[dict[str, Any]] = list(initial_rules or [])
        self._requests: list[dict[str, Any]] = []
        self._rule_hits: dict[str, int] = {}
        self._rule_fault_idx: dict[str, int] = {}
        self._webhooks: list[dict[str, Any]] = []
        self._model_list_fault: dict[str, Any] | None = None

    def record_and_decide(
        self,
        endpoint: str,
        path: str,
        payload: dict[str, Any],
        *,
        headers: dict[str, str] | None = None,
        model_override: str | None = None,
        stream_override: bool | None = None,
    ) -> tuple[dict[str, Any], dict[str, Any], int]:
        hdrs = {k.lower(): v for k, v in (headers or {}).items()}
        auth_token = _extract_auth_token(hdrs)
        auth_fp = _auth_fingerprint(auth_token)
        ctx = analyze_conversation(
            endpoint,
            payload,
            model_override=model_override,
            stream_override=stream_override,
        )
        ctx["auth_token"] = auth_token
        ctx["auth_fingerprint"] = auth_fp
        ctx["headers"] = hdrs
        with self._lock:
            step, matched_rule_id = self._match_rule_locked(ctx)
            req_idx = len(self._requests)
            fault_spec = step.get("fault")
            record = {
                "index": req_idx,
                "timestamp": time.time(),
                "received_at_ms": int(time.time() * 1000),
                "endpoint": endpoint,
                "path": path,
                "model": ctx["model"],
                "stream": ctx["stream"],
                "auth_fingerprint": auth_fp,
                "tool_round": ctx["tool_round"],
                "tool_names": ctx["tool_names"],
                "called_tools_after_user": ctx["called_tools_after_user"],
                "last_user_text": ctx["last_user_text"][:4000],
                "latest_tool_result": ctx["latest_tool_result"][:2000],
                "matched_rule_id": matched_rule_id,
                "fault_applied": fault_spec,
                "client_disconnected": False,
                "chosen_step": step,
            }
            self._requests.append(record)
        return ctx, step, req_idx

    def mark_client_disconnected(self, req_idx: int) -> None:
        with self._lock:
            if 0 <= req_idx < len(self._requests):
                self._requests[req_idx]["client_disconnected"] = True

    def set_model_list_fault(self, fault: dict[str, Any] | None) -> None:
        with self._lock:
            self._model_list_fault = dict(fault) if fault else None

    def get_model_list_fault(self) -> dict[str, Any] | None:
        with self._lock:
            return dict(self._model_list_fault) if self._model_list_fault else None

    def _match_rule_locked(self, ctx: dict[str, Any]) -> tuple[dict[str, Any], str]:
        # 1. 检查显式脚本规则（按 priority 降序、插入倒序，方便测试局部覆写）
        ordered = sorted(
            enumerate(self._rules),
            key=lambda pair: (int(pair[1].get("priority", 0)), pair[0]),
            reverse=True,
        )
        for idx, rule in ordered:
            ep_want = rule.get("endpoint")
            if ep_want and str(ep_want).lower() != ctx["endpoint"].lower():
                continue

            stream_want = rule.get("stream")
            if stream_want is not None and bool(stream_want) != bool(ctx["stream"]):
                continue

            model_pat = rule.get("model_match")
            if model_pat and not re.search(str(model_pat), ctx["model"]):
                continue

            key_pat = rule.get("api_key_match")
            if key_pat and str(key_pat) != ctx.get("auth_token", ""):
                continue

            hdr_match = rule.get("header_match")
            if isinstance(hdr_match, dict):
                hdrs = ctx.get("headers") or {}
                if not all(str(v) in hdrs.get(str(k).lower(), "") for k, v in hdr_match.items()):
                    continue

            scope_text = (
                ctx["full_text"]
                if rule.get("match_scope", "all") == "all"
                else ctx["last_user_text"]
            )
            contains_all = rule.get("match_contains") or []
            if isinstance(contains_all, str):
                contains_all = [contains_all]
            if contains_all and not all(tok in scope_text for tok in contains_all):
                continue

            any_list = rule.get("match_any") or []
            if any_list and not any(tok in scope_text for tok in any_list):
                continue

            regex_pat = rule.get("match_regex")
            if regex_pat and not re.search(regex_pat, scope_text, re.DOTALL):
                continue

            tool_res_pat = rule.get("match_tool_result")
            if tool_res_pat and tool_res_pat not in ctx["latest_tool_result"]:
                continue

            exact_turn = rule.get("turn")
            if exact_turn is not None and int(exact_turn) != ctx["tool_round"]:
                continue

            rule_id = str(rule.get("id") or f"rule-{idx}")
            max_exec = rule.get("max_executions")
            exec_key = f"__exec__:{rule_id}"
            exec_count = self._rule_hits.get(exec_key, 0)
            if max_exec is not None and exec_count >= int(max_exec):
                continue
            if ctx["tool_round"] == 0:
                self._rule_hits[exec_key] = exec_count + 1
            self._rule_hits[rule_id] = self._rule_hits.get(rule_id, 0) + 1

            # 故障序列优先按命中序号逐次消耗，耗尽后自然过渡到 steps 正常恢复
            fault_seq = rule.get("fault_sequence")
            if isinstance(fault_seq, list) and fault_seq:
                f_idx = self._rule_fault_idx.get(rule_id, 0)
                if f_idx < len(fault_seq):
                    self._rule_fault_idx[rule_id] = f_idx + 1
                    chosen_fault = fault_seq[f_idx]
                    if chosen_fault is not None:
                        return {"fault": dict(chosen_fault)}, f"{rule_id}#fault-{f_idx}"
                else:
                    self._rule_fault_idx[rule_id] = f_idx + 1

            if isinstance(rule.get("fault"), dict):
                return {"fault": dict(rule["fault"])}, f"{rule_id}#fault"

            steps = rule.get("steps")
            if isinstance(steps, list) and steps:
                step_idx = min(ctx["tool_round"], len(steps) - 1)
                return dict(steps[step_idx]), rule_id

            step: dict[str, Any] = {}
            for k in (
                "thinking",
                "text",
                "tool_calls",
                "usage",
                "delay_ms",
                "finish_reason",
                "fault",
                "corrupt_tool_call",
                "empty_response",
            ):
                if k in rule:
                    step[k] = rule[k]
            return step, rule_id

        # 2. 检查内联指令标签 `[[FAKE_LLM_STEPS:...]]`
        m_steps = re.search(
            r"\[\[FAKE_LLM_STEPS:(.*?)\]\]", ctx["full_text"], re.DOTALL
        )
        if m_steps:
            try:
                parsed = json.loads(m_steps.group(1))
                if isinstance(parsed, list) and parsed:
                    step_idx = min(ctx["tool_round"], len(parsed) - 1)
                    return dict(parsed[step_idx]), "inline-fake-llm-steps"
            except json.JSONDecodeError:
                pass

        # 3. 智能兜底响应（根据当前 tool_round 与可用工具自动闭环）
        tools = set(ctx["tool_names"])
        called = set(ctx["called_tools_after_user"])
        if ctx["tool_round"] == 0 and "submit_gate_result" in tools and "submit_gate_result" not in called:
            decision = "pass"
            reason = "Fake LLM default pass"
            route: list[str] = []
            full = ctx["full_text"]
            if "[[fake-llm:rework]]" in full:
                decision = "rework"
                reason = "Fake LLM requested rework"
            elif "[[fake-llm:human]]" in full:
                decision = "human"
                reason = "Fake LLM requested human approval"
            elif "[[fake-llm:fail]]" in full:
                decision = "fail"
                reason = "Fake LLM simulated failure"
            return (
                {
                    "thinking": "Analyzing workflow node requirements before submitting gate decision.",
                    "tool_calls": [
                        {
                            "id": f"call_{uuid.uuid4().hex[:10]}",
                            "name": "submit_gate_result",
                            "arguments": {
                                "decision": decision,
                                "reason": reason,
                                "summary": f"Simulated decision={decision} for model={ctx['model']}",
                                "route": route,
                            },
                        }
                    ],
                },
                "default-gate-tool-turn",
            )

        return (
            {
                "thinking": "Synthesizing concise execution summary.",
                "text": (
                    f"[fake-llm:{ctx['model']}] Completed turn {ctx['tool_round']} "
                    f"for prompt: {ctx['last_user_text'][:120]}"
                ),
            },
            "default-final-summary",
        )

    def get_requests(self, since: int = 0) -> list[dict[str, Any]]:
        with self._lock:
            return list(self._requests[max(0, since) :])

    def reset(self, clear_rules: bool = False) -> None:
        with self._lock:
            self._requests.clear()
            self._rule_hits.clear()
            self._rule_fault_idx.clear()
            self._webhooks.clear()
            self._model_list_fault = None
            if clear_rules:
                self._rules.clear()

    def record_webhook(self, body: dict[str, Any], headers: dict[str, str]) -> int:
        with self._lock:
            self._webhooks.append(
                {"timestamp": time.time(), "headers": headers, "body": body}
            )
            return len(self._webhooks)

    def get_webhooks(self) -> list[dict[str, Any]]:
        with self._lock:
            return list(self._webhooks)

    def set_scenario(self, rules: list[dict[str, Any]], mode: str = "replace") -> int:
        with self._lock:
            if mode == "append":
                self._rules.extend(rules)
            else:
                self._rules = list(rules)
                self._rule_fault_idx.clear()
            return len(self._rules)

    def get_scenario(self) -> dict[str, Any]:
        with self._lock:
            return {
                "rules": list(self._rules),
                "hits": dict(self._rule_hits),
                "requests_count": len(self._requests),
                "model_list_fault": self._model_list_fault,
            }


def _normalize_tool_calls(step: dict[str, Any]) -> list[dict[str, Any]]:
    raw = step.get("tool_calls") or []
    norm: list[dict[str, Any]] = []
    for idx, tc in enumerate(raw):
        call_id = str(tc.get("id") or f"call_{uuid.uuid4().hex[:12]}")
        name = str(tc["name"])
        args_obj = tc.get("arguments", {})
        if isinstance(args_obj, str):
            args_str = args_obj
            try:
                parsed_obj = json.loads(args_str)
            except json.JSONDecodeError:
                # 故障注入用例可能传入故意截断/非法的 JSON 字符串，保留原串供 wire 测试回放
                parsed_obj = {"_raw_invalid_json": args_str}
        else:
            args_str = json.dumps(args_obj, ensure_ascii=False)
            parsed_obj = args_obj
        norm.append(
            {
                "index": idx,
                "id": call_id,
                "name": name,
                "arguments_str": args_str,
                "arguments_obj": parsed_obj,
            }
        )
    return norm


def _usage_numbers(step: dict[str, Any]) -> tuple[int, int, int]:
    u = step.get("usage") or {}
    return (
        int(u.get("input_tokens", 120)),
        int(u.get("output_tokens", 48)),
        int(u.get("cached_tokens", 16)),
    )


def _split_chunks(text: str, parts: int = 2) -> list[str]:
    if not text:
        return []
    if len(text) <= parts or parts <= 1:
        return [text]
    mid = len(text) // 2
    return [text[:mid], text[mid:]]


def _apply_corrupt_tool_step(step: dict[str, Any]) -> dict[str, Any]:
    """将 ``corrupt_tool_call`` 声明转换为畸形工具调用步骤。"""
    mode = str(step.get("corrupt_tool_call") or "").strip()
    if not mode:
        return step
    patched = dict(step)
    if mode == "invalid_json_args":
        patched["tool_calls"] = [
            {"id": f"call_bad_{uuid.uuid4().hex[:8]}", "name": "submit_gate_result", "arguments": "{not-valid-json"}
        ]
    elif mode == "missing_required_arg":
        patched["tool_calls"] = [
            {"id": f"call_miss_{uuid.uuid4().hex[:8]}", "name": "submit_gate_result", "arguments": {}}
        ]
    elif mode == "unknown_tool":
        patched["tool_calls"] = [
            {
                "id": f"call_unk_{uuid.uuid4().hex[:8]}",
                "name": "nonexistent_ghost_tool_xyz",
                "arguments": {"ping": "pong"},
            }
        ]
    elif mode == "conflicting_duplicate_ids":
        dup_id = f"call_dup_{uuid.uuid4().hex[:6]}"
        patched["tool_calls"] = [
            {"id": dup_id, "name": "workflow_get_var", "arguments": {"key": "alpha"}},
            {"id": dup_id, "name": "workflow_get_var", "arguments": {"key": "beta"}},
        ]
    return patched


class FakeLlmHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server: FakeLlmServer  # type: ignore[assignment]

    def log_message(self, format: str, *args: Any) -> None:
        if self.server.verbose:
            sys.stderr.write(f"[fake-llm] {self.address_string()} - {format % args}\n")

    def _read_json_body(self) -> dict[str, Any]:
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length <= 0:
            return {}
        raw = self.rfile.read(length)
        return json.loads(raw.decode("utf-8"))

    def _send_raw(
        self,
        status: int,
        content_type: str,
        raw: bytes,
        extra_headers: dict[str, str] | None = None,
    ) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(raw)))
        for k, v in (extra_headers or {}).items():
            if k.lower() not in ("content-type", "content-length", "connection"):
                self.send_header(k, str(v))
        self.send_header("Connection", "close")
        self.end_headers()
        if raw:
            self.wfile.write(raw)
            self.wfile.flush()

    def _send_json(
        self, status: int, body: Any, extra_headers: dict[str, str] | None = None
    ) -> None:
        raw = json.dumps(body, ensure_ascii=False).encode("utf-8")
        self._send_raw(status, "application/json; charset=utf-8", raw, extra_headers)

    def _send_sse_frame(self, payload: Any, event_name: str | None = None) -> None:
        lines: list[str] = []
        if event_name:
            lines.append(f"event: {event_name}")
        data_str = payload if isinstance(payload, str) else json.dumps(payload, ensure_ascii=False)
        lines.append(f"data: {data_str}")
        chunk = ("\n".join(lines) + "\n\n").encode("utf-8")
        self.wfile.write(chunk)
        self.wfile.flush()

    def _begin_sse(self) -> None:
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()

    def _force_disconnect(self, mode: str = "close") -> None:
        try:
            if mode == "rst":
                self.connection.setsockopt(
                    socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0)
                )
        except OSError:
            pass
        try:
            self.connection.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        try:
            self.connection.close()
        except OSError:
            pass

    def _sleep_watching_client(self, secs: float, req_idx: int) -> bool:
        """在延迟或挂起期间轮询 socket，检测客户端是否提前断开连接。"""
        deadline = time.monotonic() + max(0.0, secs)
        while time.monotonic() < deadline:
            remaining = min(0.1, deadline - time.monotonic())
            try:
                readable, _, _ = select.select([self.connection], [], [], remaining)
                if readable:
                    peek = self.connection.recv(1, socket.MSG_PEEK)
                    if peek == b"":
                        self.server.engine.mark_client_disconnected(req_idx)
                        return True
            except OSError:
                self.server.engine.mark_client_disconnected(req_idx)
                return True
        return False

    def _maybe_handle_model_list_fault(self) -> bool:
        fault = self.server.engine.get_model_list_fault()
        if not fault:
            return False
        resolved = resolve_http_fault(fault)
        if fault.get("delay_ms"):
            time.sleep(int(fault["delay_ms"]) / 1000.0)
        if "raw_text" in resolved:
            self._send_raw(
                int(resolved["status"]),
                str(resolved.get("content_type", "text/plain; charset=utf-8")),
                str(resolved["raw_text"]).encode("utf-8"),
                resolved.get("headers"),
            )
        else:
            self._send_json(int(resolved["status"]), resolved.get("body", {"error": "fault"}), resolved.get("headers"))
        return True

    def _handle_mock_http(self, method: str, path: str, qs: dict[str, list[str]]) -> None:
        raw_code = path.removeprefix("/_mock/http/").strip("/")
        try:
            code = int(raw_code)
        except ValueError:
            self._send_json(400, {"error": f"Invalid mock HTTP code: {raw_code}"})
            return
        delay_ms = int((qs.get("delay_ms") or ["0"])[0] or "0")
        if delay_ms > 0:
            time.sleep(delay_ms / 1000.0)
        extra_headers: dict[str, str] = {}
        if qs.get("retry_after"):
            extra_headers["Retry-After"] = qs["retry_after"][0]
        if qs.get("redirect_to"):
            extra_headers["Location"] = qs["redirect_to"][0]
        if qs.get("body_size"):
            sz = min(int(qs["body_size"][0]), 2 * 1024 * 1024)
            self._send_raw(code, qs.get("content_type", ["text/plain"])[0], b"x" * sz, extra_headers)
            return
        body_in: Any = None
        if method in ("POST", "PUT", "PATCH"):
            try:
                length = int(self.headers.get("Content-Length", "0") or "0")
                if length > 0:
                    body_in = self.rfile.read(length).decode("utf-8", errors="replace")
            except OSError:
                body_in = None
        payload = {
            "mock_http": True,
            "method": method,
            "status": code,
            "query": {k: v[0] if len(v) == 1 else v for k, v in qs.items()},
            "body_echo": body_in,
        }
        self._send_json(code, payload, extra_headers)

    def do_GET(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path
        qs = urllib.parse.parse_qs(parsed.query)

        if path.startswith("/_mock/http/"):
            self._handle_mock_http("GET", path, qs)
            return

        if path == "/health":
            snap = self.server.engine.get_scenario()
            self._send_json(
                200,
                {
                    "status": "ok",
                    "service": "fake-llm",
                    "requests_count": snap["requests_count"],
                },
            )
            return

        if path in ("/v1/models", "/models"):
            if self._maybe_handle_model_list_fault():
                return
            self._send_json(
                200,
                {
                    "object": "list",
                    "data": [
                        {"id": "fake-gpt-4o", "object": "model", "owned_by": "fake-llm"},
                        {"id": "fake-claude", "object": "model", "owned_by": "fake-llm"},
                        {"id": "fake-qwen", "object": "model", "owned_by": "fake-llm"},
                    ],
                },
            )
            return

        if path == "/v1beta/models":
            if self._maybe_handle_model_list_fault():
                return
            self._send_json(
                200,
                {
                    "models": [
                        {"name": "models/fake-gemini", "displayName": "Fake Gemini"},
                    ]
                },
            )
            return

        if path == "/api/tags":
            if self._maybe_handle_model_list_fault():
                return
            self._send_json(
                200,
                {"models": [{"name": "fake-ollama", "model": "fake-ollama"}]},
            )
            return

        if path == "/_mock/requests":
            since = int((qs.get("since") or ["0"])[0])
            reqs = self.server.engine.get_requests(since=since)
            self._send_json(200, {"total": since + len(reqs), "requests": reqs})
            return

        if path == "/_mock/scenario":
            self._send_json(200, self.server.engine.get_scenario())
            return

        if path == "/_mock/webhook-deliveries":
            items = self.server.engine.get_webhooks()
            self._send_json(200, {"total": len(items), "deliveries": items})
            return

        self._send_json(404, {"error": f"Unknown GET path: {path}"})

    def do_PUT(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        if parsed.path.startswith("/_mock/http/"):
            self._handle_mock_http("PUT", parsed.path, urllib.parse.parse_qs(parsed.query))
            return
        self._send_json(404, {"error": f"Unknown PUT path: {parsed.path}"})

    def do_DELETE(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        if parsed.path.startswith("/_mock/http/"):
            self._handle_mock_http("DELETE", parsed.path, urllib.parse.parse_qs(parsed.query))
            return
        self._send_json(404, {"error": f"Unknown DELETE path: {parsed.path}"})

    def do_POST(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path
        qs = urllib.parse.parse_qs(parsed.query)

        if path.startswith("/_mock/http/"):
            self._handle_mock_http("POST", path, qs)
            return

        try:
            body = self._read_json_body()
        except Exception as exc:  # noqa: BLE001
            self._send_json(400, {"error": f"Invalid JSON body: {exc}"})
            return

        if path == "/_mock/webhook-sink":
            hdrs = {k.lower(): v for k, v in self.headers.items()}
            cnt = self.server.engine.record_webhook(body, hdrs)
            self._send_json(200, {"ok": True, "count": cnt})
            return

        if path == "/_mock/reset":
            clear_rules = bool(body.get("clear_rules", False))
            self.server.engine.reset(clear_rules=clear_rules)
            self._send_json(200, {"ok": True, "clear_rules": clear_rules})
            return

        if path == "/_mock/model-list-fault":
            self.server.engine.set_model_list_fault(body.get("fault"))
            self._send_json(200, {"ok": True, "fault": self.server.engine.get_model_list_fault()})
            return

        if path == "/_mock/scenario":
            rules = body.get("rules")
            if not isinstance(rules, list):
                self._send_json(400, {"error": "'rules' must be a JSON array"})
                return
            mode = str(body.get("mode", "replace"))
            total = self.server.engine.set_scenario(rules, mode=mode)
            self._send_json(200, {"ok": True, "mode": mode, "rules_count": total})
            return

        if path in ("/v1/chat/completions", "/chat/completions"):
            self._dispatch_llm("openai", path, body)
            return

        if path in ("/v1/messages", "/messages"):
            self._dispatch_llm("anthropic", path, body)
            return

        if path in ("/v1/responses", "/responses"):
            self._dispatch_llm("responses", path, body)
            return

        if path == "/api/chat":
            self._dispatch_llm("ollama", path, body)
            return

        # Google / Gemini: /v1beta/models/{model}:streamGenerateContent | :generateContent
        m_gem = re.match(r"^/(?:v1beta/)?models/([^:/]+):(streamGenerateContent|generateContent)$", path)
        if m_gem:
            gem_model, gem_action = m_gem.group(1), m_gem.group(2)
            gem_stream = gem_action == "streamGenerateContent"
            self._dispatch_llm(
                "google",
                path,
                body,
                model_override=gem_model,
                stream_override=gem_stream,
            )
            return

        self._send_json(404, {"error": f"Unknown POST path: {path}"})

    def _dispatch_llm(
        self,
        endpoint: str,
        path: str,
        body: dict[str, Any],
        *,
        model_override: str | None = None,
        stream_override: bool | None = None,
    ) -> None:
        hdrs = {k.lower(): v for k, v in self.headers.items()}
        ctx, step, req_idx = self.server.engine.record_and_decide(
            endpoint,
            path,
            body,
            headers=hdrs,
            model_override=model_override,
            stream_override=stream_override,
        )
        try:
            fault = step.get("fault")
            if isinstance(fault, dict):
                self._execute_fault(ctx, fault, req_idx)
                return
            if step.get("empty_response"):
                self._send_empty_response(ctx)
                return
            if step.get("corrupt_tool_call") == "unfinished_args":
                self._execute_fault(
                    ctx,
                    {"kind": "disconnect", "phase": "mid_tool_args", "mode": "close"},
                    req_idx,
                )
                return
            step = _apply_corrupt_tool_step(step)
            if endpoint == "openai":
                self._handle_openai_chat(ctx, step)
            elif endpoint == "anthropic":
                self._handle_anthropic_messages(ctx, step)
            elif endpoint == "responses":
                self._handle_openai_responses(ctx, step)
            elif endpoint == "google":
                self._handle_google_generate(ctx, step)
            else:
                self._handle_ollama_chat(ctx, step)
        except (BrokenPipeError, ConnectionResetError, OSError):
            self.server.engine.mark_client_disconnected(req_idx)

    def _emit_partial_prefix(self, ctx: dict[str, Any], rid: str, text: str) -> None:
        """在流内故障或中途断开前先下发一段可见文本增量。"""
        ep = ctx["endpoint"]
        if ep == "anthropic":
            self._begin_sse()
            self._send_sse_frame(
                {
                    "type": "message_start",
                    "message": {
                        "id": rid,
                        "type": "message",
                        "role": "assistant",
                        "model": ctx["model"],
                        "content": [],
                        "usage": {"input_tokens": 10, "output_tokens": 0},
                    },
                },
                event_name="message_start",
            )
            self._send_sse_frame(
                {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}},
                event_name="content_block_start",
            )
            if text:
                self._send_sse_frame(
                    {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}},
                    event_name="content_block_delta",
                )
        elif ep == "responses":
            self._begin_sse()
            self._send_sse_frame(
                {"type": "response.created", "response": {"id": rid, "model": ctx["model"]}},
                event_name="response.created",
            )
            if text:
                self._send_sse_frame(
                    {"type": "response.output_text.delta", "output_index": 0, "delta": text},
                    event_name="response.output_text.delta",
                )
        elif ep == "google":
            self._begin_sse()
            if text:
                self._send_sse_frame(
                    {
                        "candidates": [
                            {"index": 0, "content": {"role": "model", "parts": [{"text": text}]}}
                        ]
                    }
                )
        elif ep == "ollama":
            self.send_response(200)
            self.send_header("Content-Type", "application/x-ndjson; charset=utf-8")
            self.send_header("Connection", "close")
            self.end_headers()
            if text:
                line = json.dumps({"model": ctx["model"], "message": {"role": "assistant", "content": text}, "done": False}, ensure_ascii=False)
                self.wfile.write((line + "\n").encode("utf-8"))
                self.wfile.flush()
        else:
            self._begin_sse()
            if text:
                self._send_sse_frame(
                    {
                        "id": rid,
                        "object": "chat.completion.chunk",
                        "created": int(time.time()),
                        "model": ctx["model"],
                        "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": None}],
                    }
                )

    def _execute_fault(self, ctx: dict[str, Any], fault: dict[str, Any], req_idx: int) -> None:
        kind = str(fault.get("kind") or "http_status")
        delay_ms = int(fault.get("delay_ms", 0) or 0)
        if delay_ms > 0:
            if self._sleep_watching_client(delay_ms / 1000.0, req_idx):
                return
        rid = f"fault-{uuid.uuid4().hex[:10]}"

        if kind == "http_status":
            resolved = resolve_http_fault(fault)
            if "raw_text" in resolved:
                self._send_raw(
                    int(resolved["status"]),
                    str(resolved.get("content_type", "text/plain; charset=utf-8")),
                    str(resolved["raw_text"]).encode("utf-8"),
                    resolved.get("headers"),
                )
            else:
                self._send_json(
                    int(resolved["status"]),
                    resolved.get("body", {"error": "simulated error"}),
                    resolved.get("headers"),
                )
            return

        if kind == "raw_bytes":
            status = int(fault.get("status", 200))
            ctype = str(fault.get("content_type", "text/event-stream; charset=utf-8"))
            if "bytes_b64" in fault:
                raw = base64.b64decode(fault["bytes_b64"])
            else:
                raw = str(fault.get("text", "")).encode("utf-8", errors="surrogateescape")
            trunc = fault.get("truncate_at")
            if trunc is not None:
                raw = raw[: max(0, int(trunc))]
            self._send_raw(status, ctype, raw, fault.get("headers"))
            return

        if kind == "disconnect":
            phase = str(fault.get("phase", "mid_text"))
            mode = str(fault.get("mode", "close"))
            if phase == "before_headers":
                self._force_disconnect(mode)
                return
            if phase == "after_headers":
                if ctx["endpoint"] == "ollama":
                    self.send_response(200)
                    self.send_header("Content-Type", "application/x-ndjson; charset=utf-8")
                    self.send_header("Connection", "close")
                    self.end_headers()
                else:
                    self._begin_sse()
                self._force_disconnect(mode)
                return
            if phase == "mid_tool_args":
                ep = ctx["endpoint"]
                if ep == "anthropic":
                    self._begin_sse()
                    self._send_sse_frame(
                        {"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "call_half", "name": "submit_gate_result", "input": {}}},
                        event_name="content_block_start",
                    )
                    self._send_sse_frame(
                        {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": '{"decision":"pa'}},
                        event_name="content_block_delta",
                    )
                elif ep == "responses":
                    self._begin_sse()
                    self._send_sse_frame(
                        {"type": "response.output_item.added", "output_index": 0, "item": {"id": "fc_half", "type": "function_call", "call_id": "call_half", "name": "submit_gate_result", "arguments": ""}},
                        event_name="response.output_item.added",
                    )
                    self._send_sse_frame(
                        {"type": "response.function_call_arguments.delta", "output_index": 0, "item_id": "fc_half", "delta": '{"decision":"pa'},
                        event_name="response.function_call_arguments.delta",
                    )
                elif ep == "google":
                    self._begin_sse()
                    self.wfile.write(b'data: {"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"submit_gate_result","args":{"dec')
                    self.wfile.flush()
                elif ep == "ollama":
                    self.send_response(200)
                    self.send_header("Content-Type", "application/x-ndjson; charset=utf-8")
                    self.send_header("Connection", "close")
                    self.end_headers()
                    self.wfile.write(b'{"model":"fake","message":{"role":"assistant","tool_calls":[{"function":{"name":"submit_gate_result","arguments":{"dec')
                    self.wfile.flush()
                else:
                    self._begin_sse()
                    self._send_sse_frame(
                        {
                            "id": rid,
                            "object": "chat.completion.chunk",
                            "created": int(time.time()),
                            "model": ctx["model"],
                            "choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{"index": 0, "id": "call_half", "type": "function", "function": {"name": "submit_gate_result", "arguments": '{"decision":"pa'}}]}, "finish_reason": None}],
                        }
                    )
                self._force_disconnect(mode)
                return
            partial = str(fault.get("after_text", "PARTIAL_BEFORE_DROP "))
            self._emit_partial_prefix(ctx, rid, partial)
            self._force_disconnect(mode)
            return

        if kind == "in_stream_error":
            after_text = str(fault.get("after_text", ""))
            self._emit_partial_prefix(ctx, rid, after_text)
            payload, ev_name = build_in_stream_error_frame(ctx["endpoint"], fault, rid)
            if ctx["endpoint"] == "ollama":
                self.wfile.write((json.dumps(payload, ensure_ascii=False) + "\n").encode("utf-8"))
                self.wfile.flush()
            else:
                self._send_sse_frame(payload, event_name=ev_name)
            return

        if kind == "drip_stall":
            init_ms = int(fault.get("initial_delay_ms", 0) or 0)
            if init_ms > 0 and self._sleep_watching_client(init_ms / 1000.0, req_idx):
                return
            hang_secs = float(fault.get("hang_secs", 15.0))
            partial = str(fault.get("after_text", "slow-drip..."))
            if ctx["stream"]:
                self._emit_partial_prefix(ctx, rid, partial)
            self._sleep_watching_client(hang_secs, req_idx)
            return

        if kind == "empty_response":
            self._send_empty_response(ctx)
            return

        raise ValueError(f"Unsupported fault kind: {kind}")

    def _send_empty_response(self, ctx: dict[str, Any]) -> None:
        ep = ctx["endpoint"]
        if ep == "anthropic":
            if ctx["stream"]:
                self._begin_sse()
                self._send_sse_frame({"type": "message_stop"}, event_name="message_stop")
            else:
                self._send_json(200, {"id": "msg_empty", "type": "message", "role": "assistant", "content": [], "stop_reason": "end_turn"})
        elif ep == "google":
            if ctx["stream"]:
                self._begin_sse()
                self._send_sse_frame({"candidates": []})
            else:
                self._send_json(200, {"candidates": []})
        elif ep == "responses":
            if ctx["stream"]:
                self._begin_sse()
                self._send_sse_frame({"type": "response.completed", "response": {"id": "resp_empty", "status": "completed"}}, event_name="response.completed")
            else:
                self._send_json(200, {"id": "resp_empty", "object": "response", "output": []})
        elif ep == "ollama":
            if ctx["stream"]:
                self.send_response(200)
                self.send_header("Content-Type", "application/x-ndjson; charset=utf-8")
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(b'{"model":"fake","message":{"role":"assistant","content":""},"done":true}\n')
                self.wfile.flush()
            else:
                self._send_json(200, {"model": ctx["model"], "message": {"role": "assistant", "content": ""}, "done": True})
        else:
            if ctx["stream"]:
                self._begin_sse()
                self._send_sse_frame({"id": "chat_empty", "object": "chat.completion.chunk", "choices": []})
                self._send_sse_frame("[DONE]")
            else:
                self._send_json(200, {"id": "chat_empty", "object": "chat.completion", "choices": []})

    def _maybe_delay(self, step: dict[str, Any]) -> None:
        delay_ms = int(step.get("delay_ms", 0) or 0)
        if delay_ms > 0:
            time.sleep(delay_ms / 1000.0)

    def _handle_openai_chat(self, ctx: dict[str, Any], step: dict[str, Any]) -> None:
        self._maybe_delay(step)
        rid = f"chatcmpl-{uuid.uuid4().hex[:12]}"
        created = int(time.time())
        model = ctx["model"]
        tcs = _normalize_tool_calls(step)
        text = str(step.get("text") or "")
        thinking = str(step.get("thinking") or "")
        in_tok, out_tok, cached_tok = _usage_numbers(step)
        finish_reason = str(step.get("finish_reason") or ("tool_calls" if tcs else "stop"))

        if not ctx["stream"]:
            msg: dict[str, Any] = {"role": "assistant", "content": text or None}
            if tcs:
                msg["tool_calls"] = [
                    {
                        "id": tc["id"],
                        "type": "function",
                        "function": {"name": tc["name"], "arguments": tc["arguments_str"]},
                    }
                    for tc in tcs
                ]
            self._send_json(
                200,
                {
                    "id": rid,
                    "object": "chat.completion",
                    "created": created,
                    "model": model,
                    "choices": [
                        {
                            "index": 0,
                            "message": msg,
                            "finish_reason": finish_reason,
                        }
                    ],
                    "usage": {
                        "prompt_tokens": in_tok,
                        "completion_tokens": out_tok,
                        "total_tokens": in_tok + out_tok,
                        "prompt_tokens_details": {"cached_tokens": cached_tok},
                    },
                },
            )
            return

        self._begin_sse()
        if thinking:
            self._send_sse_frame(
                {
                    "id": rid,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": model,
                    "choices": [{"index": 0, "delta": {"reasoning_content": thinking}, "finish_reason": None}],
                }
            )
        if text:
            for part in _split_chunks(text, 2):
                self._send_sse_frame(
                    {
                        "id": rid,
                        "object": "chat.completion.chunk",
                        "created": created,
                        "model": model,
                        "choices": [{"index": 0, "delta": {"content": part}, "finish_reason": None}],
                    }
                )
        for tc in tcs:
            self._send_sse_frame(
                {
                    "id": rid,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": model,
                    "choices": [
                        {
                            "index": 0,
                            "delta": {
                                "role": "assistant",
                                "tool_calls": [
                                    {
                                        "index": tc["index"],
                                        "id": tc["id"],
                                        "type": "function",
                                        "function": {"name": tc["name"], "arguments": ""},
                                    }
                                ],
                            },
                            "finish_reason": None,
                        }
                    ],
                }
            )
            for frag in _split_chunks(tc["arguments_str"], 2):
                self._send_sse_frame(
                    {
                        "id": rid,
                        "object": "chat.completion.chunk",
                        "created": created,
                        "model": model,
                        "choices": [
                            {
                                "index": 0,
                                "delta": {
                                    "tool_calls": [
                                        {"index": tc["index"], "function": {"arguments": frag}}
                                    ]
                                },
                                "finish_reason": None,
                            }
                        ],
                    }
                )
        self._send_sse_frame(
            {
                "id": rid,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model,
                "choices": [{"index": 0, "delta": {}, "finish_reason": finish_reason}],
            }
        )
        self._send_sse_frame(
            {
                "id": rid,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model,
                "choices": [],
                "usage": {
                    "prompt_tokens": in_tok,
                    "completion_tokens": out_tok,
                    "total_tokens": in_tok + out_tok,
                    "prompt_tokens_details": {"cached_tokens": cached_tok},
                },
            }
        )
        self._send_sse_frame("[DONE]")

    def _handle_anthropic_messages(self, ctx: dict[str, Any], step: dict[str, Any]) -> None:
        self._maybe_delay(step)
        mid = f"msg_{uuid.uuid4().hex[:12]}"
        model = ctx["model"]
        tcs = _normalize_tool_calls(step)
        text = str(step.get("text") or "")
        thinking = str(step.get("thinking") or "")
        in_tok, out_tok, cached_tok = _usage_numbers(step)
        stop_reason = str(step.get("finish_reason") or ("tool_use" if tcs else "end_turn"))

        if not ctx["stream"]:
            blocks: list[dict[str, Any]] = []
            if text:
                blocks.append({"type": "text", "text": text})
            for tc in tcs:
                blocks.append(
                    {
                        "type": "tool_use",
                        "id": tc["id"],
                        "name": tc["name"],
                        "input": tc["arguments_obj"],
                    }
                )
            self._send_json(
                200,
                {
                    "id": mid,
                    "type": "message",
                    "role": "assistant",
                    "model": model,
                    "content": blocks,
                    "stop_reason": stop_reason,
                    "usage": {
                        "input_tokens": in_tok,
                        "output_tokens": out_tok,
                        "cache_read_input_tokens": cached_tok,
                    },
                },
            )
            return

        self._begin_sse()
        self._send_sse_frame(
            {
                "type": "message_start",
                "message": {
                    "id": mid,
                    "type": "message",
                    "role": "assistant",
                    "model": model,
                    "content": [],
                    "usage": {
                        "input_tokens": in_tok,
                        "cache_read_input_tokens": cached_tok,
                        "output_tokens": 0,
                    },
                },
            },
            event_name="message_start",
        )
        blk_idx = 0
        if thinking:
            self._send_sse_frame(
                {
                    "type": "content_block_start",
                    "index": blk_idx,
                    "content_block": {"type": "thinking", "thinking": ""},
                },
                event_name="content_block_start",
            )
            self._send_sse_frame(
                {
                    "type": "content_block_delta",
                    "index": blk_idx,
                    "delta": {"type": "thinking_delta", "thinking": thinking},
                },
                event_name="content_block_delta",
            )
            self._send_sse_frame(
                {"type": "content_block_stop", "index": blk_idx},
                event_name="content_block_stop",
            )
            blk_idx += 1
        if text:
            self._send_sse_frame(
                {
                    "type": "content_block_start",
                    "index": blk_idx,
                    "content_block": {"type": "text", "text": ""},
                },
                event_name="content_block_start",
            )
            self._send_sse_frame(
                {
                    "type": "content_block_delta",
                    "index": blk_idx,
                    "delta": {"type": "text_delta", "text": text},
                },
                event_name="content_block_delta",
            )
            self._send_sse_frame(
                {"type": "content_block_stop", "index": blk_idx},
                event_name="content_block_stop",
            )
            blk_idx += 1
        for tc in tcs:
            self._send_sse_frame(
                {
                    "type": "content_block_start",
                    "index": blk_idx,
                    "content_block": {"type": "tool_use", "id": tc["id"], "name": tc["name"], "input": {}},
                },
                event_name="content_block_start",
            )
            self._send_sse_frame(
                {
                    "type": "content_block_delta",
                    "index": blk_idx,
                    "delta": {"type": "input_json_delta", "partial_json": tc["arguments_str"]},
                },
                event_name="content_block_delta",
            )
            self._send_sse_frame(
                {"type": "content_block_stop", "index": blk_idx},
                event_name="content_block_stop",
            )
            blk_idx += 1
        self._send_sse_frame(
            {
                "type": "message_delta",
                "delta": {"stop_reason": stop_reason},
                "usage": {"output_tokens": out_tok},
            },
            event_name="message_delta",
        )
        self._send_sse_frame({"type": "message_stop"}, event_name="message_stop")

    def _handle_openai_responses(self, ctx: dict[str, Any], step: dict[str, Any]) -> None:
        self._maybe_delay(step)
        resp_id = f"resp_{uuid.uuid4().hex[:12]}"
        model = ctx["model"]
        tcs = _normalize_tool_calls(step)
        text = str(step.get("text") or "")
        in_tok, out_tok, cached_tok = _usage_numbers(step)
        finish_reason = str(step.get("finish_reason") or "")

        if not ctx["stream"]:
            output: list[dict[str, Any]] = []
            if text:
                output.append(
                    {
                        "type": "message",
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": text}],
                    }
                )
            for tc in tcs:
                output.append(
                    {
                        "type": "function_call",
                        "id": f"fc_{tc['id']}",
                        "call_id": tc["id"],
                        "name": tc["name"],
                        "arguments": tc["arguments_str"],
                    }
                )
            self._send_json(
                200,
                {
                    "id": resp_id,
                    "object": "response",
                    "model": model,
                    "status": "incomplete" if finish_reason in ("length", "incomplete") else "completed",
                    "output": output,
                    "usage": {
                        "input_tokens": in_tok,
                        "output_tokens": out_tok,
                        "input_tokens_details": {"cached_tokens": cached_tok},
                    },
                },
            )
            return

        self._begin_sse()
        self._send_sse_frame(
            {"type": "response.created", "response": {"id": resp_id, "model": model}},
            event_name="response.created",
        )
        out_idx = 0
        if text:
            self._send_sse_frame(
                {"type": "response.output_text.delta", "output_index": out_idx, "delta": text},
                event_name="response.output_text.delta",
            )
            out_idx += 1
        for tc in tcs:
            item_id = f"fc_{tc['id']}"
            self._send_sse_frame(
                {
                    "type": "response.output_item.added",
                    "output_index": out_idx,
                    "item": {
                        "id": item_id,
                        "type": "function_call",
                        "call_id": tc["id"],
                        "name": tc["name"],
                        "arguments": "",
                    },
                },
                event_name="response.output_item.added",
            )
            self._send_sse_frame(
                {
                    "type": "response.function_call_arguments.delta",
                    "output_index": out_idx,
                    "item_id": item_id,
                    "delta": tc["arguments_str"],
                },
                event_name="response.function_call_arguments.delta",
            )
            self._send_sse_frame(
                {
                    "type": "response.function_call_arguments.done",
                    "output_index": out_idx,
                    "item_id": item_id,
                    "arguments": tc["arguments_str"],
                },
                event_name="response.function_call_arguments.done",
            )
            out_idx += 1
        if finish_reason in ("length", "max_output_tokens", "incomplete"):
            self._send_sse_frame(
                {
                    "type": "response.incomplete",
                    "response": {
                        "id": resp_id,
                        "status": "incomplete",
                        "incomplete_details": {"reason": "max_output_tokens"},
                        "usage": {
                            "input_tokens": in_tok,
                            "output_tokens": out_tok,
                            "input_tokens_details": {"cached_tokens": cached_tok},
                        },
                    },
                },
                event_name="response.incomplete",
            )
            return
        self._send_sse_frame(
            {
                "type": "response.completed",
                "response": {
                    "id": resp_id,
                    "status": "completed",
                    "usage": {
                        "input_tokens": in_tok,
                        "output_tokens": out_tok,
                        "input_tokens_details": {"cached_tokens": cached_tok},
                    },
                },
            },
            event_name="response.completed",
        )

    def _handle_google_generate(self, ctx: dict[str, Any], step: dict[str, Any]) -> None:
        self._maybe_delay(step)
        tcs = _normalize_tool_calls(step)
        text = str(step.get("text") or "")
        in_tok, out_tok, cached_tok = _usage_numbers(step)
        raw_fr = str(step.get("finish_reason") or "STOP")
        finish_reason = "MAX_TOKENS" if raw_fr.lower() in ("length", "max_tokens") else raw_fr.upper()

        parts: list[dict[str, Any]] = []
        if text:
            parts.append({"text": text})
        for tc in tcs:
            parts.append({"functionCall": {"name": tc["name"], "args": tc["arguments_obj"]}})
        usage_meta = {
            "promptTokenCount": in_tok,
            "candidatesTokenCount": out_tok,
            "cachedContentTokenCount": cached_tok,
            "totalTokenCount": in_tok + out_tok,
        }

        if not ctx["stream"]:
            self._send_json(
                200,
                {
                    "candidates": [
                        {
                            "index": 0,
                            "content": {"role": "model", "parts": parts},
                            "finishReason": finish_reason,
                        }
                    ],
                    "usageMetadata": usage_meta,
                },
            )
            return

        self._begin_sse()
        if text:
            for chunk in _split_chunks(text, 2):
                self._send_sse_frame(
                    {
                        "candidates": [
                            {"index": 0, "content": {"role": "model", "parts": [{"text": chunk}]}}
                        ],
                        "usageMetadata": usage_meta,
                    }
                )
        for tc in tcs:
            self._send_sse_frame(
                {
                    "candidates": [
                        {
                            "index": 0,
                            "content": {
                                "role": "model",
                                "parts": [{"functionCall": {"name": tc["name"], "args": tc["arguments_obj"]}}],
                            },
                        }
                    ],
                    "usageMetadata": usage_meta,
                }
            )
        self._send_sse_frame(
            {
                "candidates": [
                    {
                        "index": 0,
                        "content": {"role": "model", "parts": []},
                        "finishReason": finish_reason,
                    }
                ],
                "usageMetadata": usage_meta,
            }
        )

    def _handle_ollama_chat(self, ctx: dict[str, Any], step: dict[str, Any]) -> None:
        self._maybe_delay(step)
        model = ctx["model"]
        tcs = _normalize_tool_calls(step)
        text = str(step.get("text") or "")
        in_tok, out_tok, _ = _usage_numbers(step)
        done_reason = str(step.get("finish_reason") or "stop")

        ollama_tcs = [
            {"id": tc["id"], "function": {"name": tc["name"], "arguments": tc["arguments_obj"]}}
            for tc in tcs
        ]
        if not ctx["stream"]:
            msg: dict[str, Any] = {"role": "assistant", "content": text}
            if ollama_tcs:
                msg["tool_calls"] = ollama_tcs
            self._send_json(
                200,
                {
                    "model": model,
                    "message": msg,
                    "done": True,
                    "done_reason": done_reason,
                    "prompt_eval_count": in_tok,
                    "eval_count": out_tok,
                },
            )
            return

        self.send_response(200)
        self.send_header("Content-Type", "application/x-ndjson; charset=utf-8")
        self.send_header("Connection", "close")
        self.end_headers()
        if text:
            line = json.dumps({"model": model, "message": {"role": "assistant", "content": text}, "done": False}, ensure_ascii=False)
            self.wfile.write((line + "\n").encode("utf-8"))
        for tc in ollama_tcs:
            line = json.dumps({"model": model, "message": {"role": "assistant", "content": "", "tool_calls": [tc]}, "done": False}, ensure_ascii=False)
            self.wfile.write((line + "\n").encode("utf-8"))
        done_line = json.dumps(
            {
                "model": model,
                "message": {"role": "assistant", "content": ""},
                "done": True,
                "done_reason": done_reason,
                "prompt_eval_count": in_tok,
                "eval_count": out_tok,
            },
            ensure_ascii=False,
        )
        self.wfile.write((done_line + "\n").encode("utf-8"))
        self.wfile.flush()


class FakeLlmServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(
        self,
        host: str,
        port: int,
        engine: ScenarioEngine,
        verbose: bool = False,
    ) -> None:
        self.engine = engine
        self.verbose = verbose
        super().__init__((host, port), FakeLlmHandler)


def load_rules_file(path: str | None) -> list[dict[str, Any]]:
    if not path:
        return []
    with open(path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    if isinstance(data, dict):
        return list(data.get("rules") or [])
    if isinstance(data, list):
        return list(data)
    raise ValueError(f"Unsupported scenario file root type in {path}")


def main() -> int:
    parser = argparse.ArgumentParser(description="ZhuYe-Flow 可编程伪装 LLM 服务")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=18080)
    parser.add_argument("--scenario-file", default=None)
    parser.add_argument("--port-file", default=None, help="启动监听后写入实际端口号到指定文件")
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args()

    rules = load_rules_file(args.scenario_file)
    engine = ScenarioEngine(initial_rules=rules)
    srv = FakeLlmServer(args.host, args.port, engine, verbose=args.verbose)
    actual_port = srv.server_address[1]

    if args.port_file:
        os.makedirs(os.path.dirname(os.path.abspath(args.port_file)), exist_ok=True)
        with open(args.port_file, "w", encoding="utf-8") as fh:
            fh.write(str(actual_port))

    def _shutdown(_sig: int, _frame: Any) -> None:
        threading.Thread(target=srv.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _shutdown)
    signal.signal(signal.SIGINT, _shutdown)

    sys.stdout.write(f"fake-llm listening on http://{args.host}:{actual_port}\n")
    sys.stdout.flush()
    try:
        srv.serve_forever(poll_interval=0.2)
    finally:
        srv.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
