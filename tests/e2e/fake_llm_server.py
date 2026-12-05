#!/usr/bin/env python3
"""
ZhuYe-Flow 可编程伪装 LLM HTTP 服务（零外部依赖，仅用 Python 标准库）。

支持多协议网关形态，可用于驱动 `ZhuYeNativeHarness` 与各类外部 CLI 进行全真 HTTP/SSE 端到端测试：
- OpenAI Chat Completions: `POST /v1/chat/completions`, `POST /chat/completions`（SSE 与非流式 JSON）
- OpenAI Responses API:    `POST /v1/responses`, `POST /responses`（SSE 与非流式 JSON）
- OpenAI Models List:      `GET /v1/models`, `GET /models`
- Anthropic Messages API:  `POST /v1/messages`, `POST /messages`（SSE 与非流式 JSON）
- Ollama Chat / Tags API:  `POST /api/chat`（NDJSON 流与非流式 JSON）、`GET /api/tags`
- 测试控制面端点:
  - `GET  /health`           健康检查与请求计数
  - `GET  /_mock/requests`   查询捕获到的全部 LLM 请求详情（支持 `?since=N`）
  - `POST /_mock/reset`      清空请求历史与计数器（可选 `"clear_rules": true`）
  - `GET  /_mock/scenario`   查看当前脚本化规则列表
  - `POST /_mock/scenario`   动态替换或追加响应规则（`"mode": "replace" | "append"`）
"""

from __future__ import annotations

import argparse
import json
import os
import re
import signal
import sys
import threading
import time
import urllib.parse
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any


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
        return "\n".join(p for p in parts if p)
    if content is None:
        return ""
    return json.dumps(content, ensure_ascii=False)


def _is_synthetic_reminder(text: str) -> bool:
    stripped = text.lstrip()
    return stripped.startswith("<system-reminder>") or stripped.startswith("<loop-guard>")


def analyze_conversation(endpoint: str, payload: dict[str, Any]) -> dict[str, Any]:
    """统一提取请求中的模型、可用工具、最近用户指令、工具回合数与工具回传结果。"""
    model = str(payload.get("model") or "fake-gpt-4o")
    stream = bool(payload.get("stream", False))

    tool_names: list[str] = []
    for t in payload.get("tools") or []:
        if not isinstance(t, dict):
            continue
        if isinstance(t.get("function"), dict) and t["function"].get("name"):
            tool_names.append(str(t["function"]["name"]))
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
    """线程安全的伪装 LLM 规则引擎与请求记录器。"""

    def __init__(self, initial_rules: list[dict[str, Any]] | None = None) -> None:
        self._lock = threading.Lock()
        self._rules: list[dict[str, Any]] = list(initial_rules or [])
        self._requests: list[dict[str, Any]] = []
        self._rule_hits: dict[str, int] = {}
        self._webhooks: list[dict[str, Any]] = []

    def record_and_decide(
        self, endpoint: str, path: str, payload: dict[str, Any]
    ) -> tuple[dict[str, Any], dict[str, Any]]:
        ctx = analyze_conversation(endpoint, payload)
        with self._lock:
            step, matched_rule_id = self._match_rule_locked(ctx)
            req_idx = len(self._requests)
            record = {
                "index": req_idx,
                "timestamp": time.time(),
                "endpoint": endpoint,
                "path": path,
                "model": ctx["model"],
                "stream": ctx["stream"],
                "tool_round": ctx["tool_round"],
                "tool_names": ctx["tool_names"],
                "called_tools_after_user": ctx["called_tools_after_user"],
                "last_user_text": ctx["last_user_text"][:4000],
                "latest_tool_result": ctx["latest_tool_result"][:2000],
                "matched_rule_id": matched_rule_id,
                "chosen_step": step,
            }
            self._requests.append(record)
        return ctx, step

    def _match_rule_locked(self, ctx: dict[str, Any]) -> tuple[dict[str, Any], str]:
        # 1. 检查显式脚本规则（后追加规则优先级高于前置规则，方便测试覆写；或按插入倒序/priority 排序）
        ordered = sorted(
            enumerate(self._rules),
            key=lambda pair: (int(pair[1].get("priority", 0)), pair[0]),
            reverse=True,
        )
        for idx, rule in ordered:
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

            steps = rule.get("steps")
            if isinstance(steps, list) and steps:
                step_idx = min(ctx["tool_round"], len(steps) - 1)
                return dict(steps[step_idx]), rule_id

            step: dict[str, Any] = {}
            for k in ("thinking", "text", "tool_calls", "usage", "delay_ms"):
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
            self._webhooks.clear()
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
            return len(self._rules)

    def get_scenario(self) -> dict[str, Any]:
        with self._lock:
            return {
                "rules": list(self._rules),
                "hits": dict(self._rule_hits),
                "requests_count": len(self._requests),
            }


def _normalize_tool_calls(step: dict[str, Any]) -> list[dict[str, Any]]:
    raw = step.get("tool_calls") or []
    norm: list[dict[str, Any]] = []
    for idx, tc in enumerate(raw):
        call_id = str(tc.get("id") or f"call_{uuid.uuid4().hex[:12]}")
        name = str(tc["name"])
        args_obj = tc.get("arguments", {})
        args_str = args_obj if isinstance(args_obj, str) else json.dumps(args_obj, ensure_ascii=False)
        norm.append(
            {
                "index": idx,
                "id": call_id,
                "name": name,
                "arguments_str": args_str,
                "arguments_obj": args_obj if isinstance(args_obj, dict) else json.loads(args_str),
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

    def _send_json(self, status: int, body: Any) -> None:
        raw = json.dumps(body, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(raw)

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

    def do_GET(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path
        qs = urllib.parse.parse_qs(parsed.query)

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

        if path == "/api/tags":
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

    def do_POST(self) -> None:
        path = urllib.parse.urlparse(self.path).path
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
            ctx, step = self.server.engine.record_and_decide("openai", path, body)
            self._handle_openai_chat(ctx, step)
            return

        if path in ("/v1/messages", "/messages"):
            ctx, step = self.server.engine.record_and_decide("anthropic", path, body)
            self._handle_anthropic_messages(ctx, step)
            return

        if path in ("/v1/responses", "/responses"):
            ctx, step = self.server.engine.record_and_decide("responses", path, body)
            self._handle_openai_responses(ctx, step)
            return

        if path == "/api/chat":
            ctx, step = self.server.engine.record_and_decide("ollama", path, body)
            self._handle_ollama_chat(ctx, step)
            return

        self._send_json(404, {"error": f"Unknown POST path: {path}"})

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
                            "finish_reason": "tool_calls" if tcs else "stop",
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
                "choices": [
                    {
                        "index": 0,
                        "delta": {},
                        "finish_reason": "tool_calls" if tcs else "stop",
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
        stop_reason = "tool_use" if tcs else "end_turn"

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

    def _handle_ollama_chat(self, ctx: dict[str, Any], step: dict[str, Any]) -> None:
        self._maybe_delay(step)
        model = ctx["model"]
        tcs = _normalize_tool_calls(step)
        text = str(step.get("text") or "")
        in_tok, out_tok, _ = _usage_numbers(step)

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
