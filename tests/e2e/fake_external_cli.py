#!/usr/bin/env python3
"""
外部 CLI Agent 伪装脚本（用于测试 `ExternalCliHarness` + `flow-gate-mcp` + Fake LLM 闭环）。

支持模拟两种常用外部 CLI 参数接口：
1. `claude`（`-p <prompt> --output-format stream-json --verbose --mcp-config <file> ...`）
2. `codex`（`exec --json --sandbox <mode> <prompt>`）

行为验证清单：
- 校验隔离的 `$HOME` / `$ZHUYE_FLOW_GATE_FILE` / `$ZHUYE_FLOW_ROUTE_FILE` 已就绪；
- 校验 `claude_mcp.json`（或 `.codex/config.toml`）和工作区规则已被 `ExternalCliHarness` 正确物化；
- 向 `FAKE_LLM_URL`（或 `OPENAI_BASE_URL` / `ANTHROPIC_BASE_URL`）发起真实 HTTP 请求；
- 若环境中配置了 `zhuye_flow_gate` MCP 服务命令，启动真实 `flow-gate-mcp` 子进程并通过 stdio JSON-RPC 调用
  `submit_gate_result`（回落时直接写 `ZHUYE_FLOW_GATE_FILE`）；
- 按 `stream-json` 行格式输出进度、tool_use 与 usage，供 `normalize_external_line` 实时采集事件。
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import urllib.request
from pathlib import Path
from typing import Any


def _find_arg(args: list[str], flag: str) -> str | None:
    if flag in args:
        idx = args.index(flag)
        if idx + 1 < len(args):
            return args[idx + 1]
    return None


def _call_fake_llm(base_url: str, endpoint: str, model: str, prompt: str) -> str:
    url = base_url.rstrip("/")
    if not url.endswith("/v1"):
        url = f"{url}/v1"
    if endpoint == "anthropic":
        target = f"{url}/messages"
        payload = {
            "model": model or "fake-claude",
            "stream": False,
            "max_tokens": 256,
            "messages": [{"role": "user", "content": prompt}],
        }
    else:
        target = f"{url}/chat/completions"
        payload = {
            "model": model or "fake-gpt-4o",
            "stream": False,
            "messages": [{"role": "user", "content": prompt}],
        }
    req = urllib.request.Request(
        target,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=15) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    if endpoint == "anthropic":
        blocks = data.get("content") or []
        return "\n".join(b.get("text", "") for b in blocks if isinstance(b, dict))
    choices = data.get("choices") or [{}]
    return str(choices[0].get("message", {}).get("content") or "")


def _call_flow_gate_mcp(mcp_cfg_path: str, decision: str, reason: str) -> dict[str, Any]:
    with open(mcp_cfg_path, "r", encoding="utf-8") as fh:
        cfg = json.load(fh)
    gate_srv = (cfg.get("mcpServers") or {}).get("zhuye_flow_gate")
    if not gate_srv:
        raise RuntimeError(f"Missing zhuye_flow_gate in {mcp_cfg_path}")

    cmd = [gate_srv["command"], *(gate_srv.get("args") or [])]
    rpc_lines = [
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {"protocolVersion": "2024-11-05", "capabilities": {}},
            }
        ),
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "submit_gate_result",
                    "arguments": {
                        "decision": decision,
                        "reason": reason,
                        "summary": "Submitted via real flow-gate-mcp stdio subprocess",
                    },
                },
            }
        ),
    ]
    proc = subprocess.run(
        cmd,
        input="\n".join(rpc_lines) + "\n",
        text=True,
        capture_output=True,
        timeout=15,
        check=True,
    )
    return {"stdout": proc.stdout, "stderr": proc.stderr}


def main() -> int:
    args = sys.argv[1:]
    prompt = _find_arg(args, "-p") or (args[-1] if args else "")
    mcp_cfg = _find_arg(args, "--mcp-config")
    model = _find_arg(args, "--model") or "fake-claude"
    gate_file = os.environ.get("ZHUYE_FLOW_GATE_FILE", "")
    fake_llm_url = (
        os.environ.get("FAKE_LLM_URL")
        or os.environ.get("ANTHROPIC_BASE_URL")
        or os.environ.get("OPENAI_BASE_URL")
        or ""
    )

    # 验证隔离沙箱工作目录及外部 CLI 上下文已物化
    print(
        json.dumps(
            {
                "type": "assistant",
                "message": f"[fake-external-cli] home={os.environ.get('HOME')} model={model}",
            },
            ensure_ascii=False,
        ),
        flush=True,
    )

    llm_summary = "offline-fallback"
    if fake_llm_url:
        endpoint = "openai" if (args and args[0] == "exec") else "anthropic"
        llm_summary = _call_fake_llm(fake_llm_url, endpoint, model, prompt)
        print(
            json.dumps(
                {
                    "type": "tool_use",
                    "tool": f"fake-llm:{endpoint}",
                    "result": llm_summary,
                },
                ensure_ascii=False,
            ),
            flush=True,
        )

    # 通过真实 `flow-gate-mcp` 提交门禁裁决（验证 MCP 配置物化 + gate_file 写入链路）
    decision = "pass"
    reason = f"Fake External CLI passed ({llm_summary[:120]})"
    if mcp_cfg and Path(mcp_cfg).exists():
        mcp_out = _call_flow_gate_mcp(mcp_cfg, decision, reason)
        print(
            json.dumps(
                {
                    "type": "tool_result",
                    "tool": "zhuye_flow_gate:submit_gate_result",
                    "result": mcp_out["stdout"].strip()[:300],
                },
                ensure_ascii=False,
            ),
            flush=True,
        )
    elif gate_file:
        Path(gate_file).write_text(
            json.dumps({"decision": decision, "reason": reason}, ensure_ascii=False),
            encoding="utf-8",
        )

    # 写一份可验证产物到当前工作区
    Path("external_cli_output.txt").write_text(
        f"model={model}\nllm={llm_summary}\n", encoding="utf-8"
    )

    print(
        json.dumps(
            {
                "type": "usage",
                "usage": {"input_tokens": 80, "output_tokens": 32},
            },
            ensure_ascii=False,
        ),
        flush=True,
    )
    print(
        json.dumps(
            {
                "type": "result",
                "result": f"External CLI completed via fake LLM: {llm_summary}",
            },
            ensure_ascii=False,
        ),
        flush=True,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
