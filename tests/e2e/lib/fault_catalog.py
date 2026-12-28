"""LLM 故障注入标准目录与 5 协议错误响应模板（零外部依赖）。

供 ``fake_llm_server.py``、故障场景 ``S13``–``S17`` 与 Playwright 故障态用例共享，
确保 HTTP 状态码、计费耗尽文案、流内 error 帧与畸变工具调用口径一致。
"""

from __future__ import annotations

import copy
from typing import Any

# 标准 HTTP 故障预设表（按厂商真实错误体构造，覆盖重试、冷却、耗尽与非重试路径）
HTTP_FAULT_PRESETS: dict[str, dict[str, Any]] = {
    "invalid_request_400": {
        "status": 400,
        "body": {
            "error": {
                "message": "Invalid request payload: unsupported parameter",
                "type": "invalid_request_error",
                "code": "invalid_value",
            }
        },
    },
    "context_overflow_openai": {
        "status": 400,
        "body": {
            "error": {
                "message": "This model's maximum context length is 128000 tokens. context_length_exceeded",
                "type": "invalid_request_error",
                "code": "context_length_exceeded",
            }
        },
    },
    "context_overflow_anthropic": {
        "status": 400,
        "body": {
            "type": "error",
            "error": {
                "type": "invalid_request_error",
                "message": "prompt is too long: 210000 tokens > 200000 maximum",
            },
        },
    },
    "context_overflow_generic": {
        "status": 400,
        "body": {
            "error": {
                "message": "Request has too many tokens; maximum context length exceeded",
                "type": "invalid_request_error",
            }
        },
    },
    "quota_400": {
        "status": 400,
        "body": {
            "error": {
                "message": "insufficient_quota: account balance is exhausted",
                "type": "insufficient_quota",
                "code": "1113",
            }
        },
    },
    "auth_401": {
        "status": 401,
        "body": {
            "error": {
                "message": "Incorrect API key provided",
                "type": "authentication_error",
                "code": "invalid_api_key",
            }
        },
    },
    "wallet_402": {
        "status": 402,
        "body": {
            "error": {
                "message": "Insufficient Balance",
                "type": "insufficient_quota",
                "code": "insufficient_balance",
            }
        },
    },
    "forbidden_403": {
        "status": 403,
        "body": {
            "error": {
                "message": "Access forbidden for this model or region",
                "type": "permission_error",
                "code": "forbidden",
            }
        },
    },
    "model_not_found_404": {
        "status": 404,
        "body": {
            "error": {
                "message": "model 'fake-missing-model' not found",
                "type": "not_found_error",
                "code": "model_not_found",
            }
        },
    },
    "timeout_408": {
        "status": 408,
        "body": {
            "error": {
                "message": "Upstream request timeout",
                "type": "timeout_error",
                "code": "request_timeout",
            }
        },
    },
    "payload_too_large_413": {
        "status": 413,
        "body": {
            "error": {
                "message": "Request entity too large",
                "type": "invalid_request_error",
                "code": "payload_too_large",
            }
        },
    },
    "unprocessable_422": {
        "status": 422,
        "body": {
            "error": {
                "message": "Unprocessable tool schema",
                "type": "invalid_request_error",
                "code": "unprocessable_entity",
            }
        },
    },
    "rate_limit_429": {
        "status": 429,
        "headers": {"Retry-After": "1"},
        "body": {
            "error": {
                "message": "Rate limit reached for requests",
                "type": "rate_limit_error",
                "code": "rate_limit_exceeded",
            }
        },
    },
    "insufficient_quota_429": {
        "status": 429,
        "body": {
            "error": {
                "message": "You exceeded your current quota, please check your plan and billing details.",
                "type": "insufficient_quota",
                "code": "insufficient_quota",
            }
        },
    },
    "resource_exhausted_429": {
        "status": 429,
        "body": {
            "error": {
                "code": 429,
                "message": "Quota exceeded for metric: RESOURCE_EXHAUSTED",
                "status": "RESOURCE_EXHAUSTED",
            }
        },
    },
    "usage_limit_429": {
        "status": 429,
        "body": {
            "type": "error",
            "error": {
                "type": "rate_limit_error",
                "message": "usage_limit_reached: 5-hour quota window exhausted",
            },
        },
    },
    "internal_500": {
        "status": 500,
        "body": {
            "error": {
                "message": "Internal server error",
                "type": "server_error",
                "code": "internal_error",
            }
        },
    },
    "bad_gateway_html_502": {
        "status": 502,
        "content_type": "text/html; charset=utf-8",
        "raw_text": "<html><body><h1>502 Bad Gateway</h1><p>nginx</p></body></html>",
    },
    "unavailable_503": {
        "status": 503,
        "headers": {"Retry-After": "1"},
        "body": {
            "error": {
                "message": "Service temporarily unavailable",
                "type": "server_error",
                "code": "service_unavailable",
            }
        },
    },
    "gateway_timeout_504": {
        "status": 504,
        "body": {
            "error": {
                "message": "Gateway timeout waiting for upstream model",
                "type": "timeout_error",
                "code": "gateway_timeout",
            }
        },
    },
    "overloaded_529": {
        "status": 529,
        "headers": {"Retry-After": "1"},
        "body": {
            "type": "error",
            "error": {
                "type": "overloaded_error",
                "message": "Overloaded",
            },
        },
    },
}


def resolve_http_fault(fault: dict[str, Any]) -> dict[str, Any]:
    """合并 ``preset`` 与调用方显式覆写字段，产出完整 HTTP 故障规格。"""
    preset_name = fault.get("preset")
    base: dict[str, Any] = {}
    if preset_name:
        if preset_name not in HTTP_FAULT_PRESETS:
            known = ", ".join(sorted(HTTP_FAULT_PRESETS))
            raise ValueError(f"未知 HTTP 故障预设 `{preset_name}`（可选: {known}）")
        base = copy.deepcopy(HTTP_FAULT_PRESETS[preset_name])
    merged = {**base, **fault}
    if "headers" in base or "headers" in fault:
        hdrs = dict(base.get("headers") or {})
        hdrs.update(fault.get("headers") or {})
        merged["headers"] = hdrs
    merged.setdefault("status", 500)
    return merged


def build_in_stream_error_frame(
    endpoint: str,
    fault: dict[str, Any],
    resp_id: str,
) -> tuple[dict[str, Any], str | None]:
    """按 5 种模型协议生成原生流内错误帧载荷及可选 SSE ``event:`` 名称。"""
    err_type = str(fault.get("error_type") or "server_error")
    err_code = fault.get("code", err_type)
    message = str(fault.get("message") or f"Simulated {endpoint} in-stream error: {err_type}")
    retry_after_ms = fault.get("retry_after_ms")

    if endpoint == "anthropic":
        err_obj: dict[str, Any] = {"type": err_type, "message": message}
        if retry_after_ms is not None:
            err_obj["retry_after_ms"] = int(retry_after_ms)
        return {"type": "error", "error": err_obj}, "error"

    if endpoint == "responses":
        ev_name = str(fault.get("event_name") or "response.failed")
        err_obj = {"code": str(err_code), "type": err_type, "message": message}
        if ev_name == "error":
            return {"type": "error", "error": err_obj, "code": str(err_code), "message": message}, "error"
        return {
            "type": "response.failed",
            "response": {"id": resp_id, "status": "failed", "error": err_obj},
        }, "response.failed"

    if endpoint == "google":
        code_num = int(err_code) if isinstance(err_code, int) or str(err_code).isdigit() else 500
        return {
            "error": {
                "code": code_num,
                "status": err_type,
                "message": message,
            }
        }, None

    if endpoint == "ollama":
        return {"error": message, "done": True}, None

    # OpenAI Chat Completions 默认格式
    err_obj = {"message": message, "type": err_type, "code": err_code}
    return {"error": err_obj}, None


def build_fault_rule(
    rule_id: str,
    match_contains: str | list[str],
    *,
    faults: list[dict[str, Any]] | None = None,
    fault: dict[str, Any] | None = None,
    steps: list[dict[str, Any]] | None = None,
    endpoint: str | None = None,
    stream: bool | None = None,
    api_key_match: str | None = None,
    priority: int = 50,
    max_executions: int | None = None,
    turn: int | None = None,
) -> dict[str, Any]:
    """构造可复用的 Fake LLM 故障注入规则字典。"""
    tokens = [match_contains] if isinstance(match_contains, str) else list(match_contains)
    rule: dict[str, Any] = {
        "id": rule_id,
        "priority": priority,
        "match_contains": tokens,
    }
    if endpoint is not None:
        rule["endpoint"] = endpoint
    if stream is not None:
        rule["stream"] = stream
    if api_key_match is not None:
        rule["api_key_match"] = api_key_match
    if max_executions is not None:
        rule["max_executions"] = max_executions
    if turn is not None:
        rule["turn"] = turn
    if faults is not None:
        rule["fault_sequence"] = list(faults)
    elif fault is not None:
        rule["fault"] = dict(fault)
    if steps is not None:
        rule["steps"] = list(steps)
    return rule


def http_fault(preset: str, **overrides: Any) -> dict[str, Any]:
    """快捷构造基于预设模板的 HTTP 故障条目。"""
    entry: dict[str, Any] = {"kind": "http_status", "preset": preset}
    entry.update(overrides)
    return entry
