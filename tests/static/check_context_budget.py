#!/usr/bin/env python3
"""校验外部 CLI 黑名单 JSON 合法性及 MCP/工具 Schema 字节预算棘轮。"""

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def main() -> int:
    errors: list[str] = []

    bl_path = ROOT / "provider-cli-blocklist.json"
    if not bl_path.is_file():
        errors.append("缺少 provider-cli-blocklist.json")
    else:
        try:
            bl = json.loads(bl_path.read_text(encoding="utf-8"))
            if not isinstance(bl.get("blocked"), dict):
                errors.append("provider-cli-blocklist.json 的 blocked 必须为对象")
            else:
                for k, v in bl["blocked"].items():
                    if not isinstance(v, list) or not all(isinstance(x, str) for x in v):
                        errors.append(f"blocklist `{k}` 必须为字符串数组")
        except Exception as exc:
            errors.append(f"解析 provider-cli-blocklist.json 失败: {exc}")

    budget_path = ROOT / "tests" / "agent-context-budget.json"
    if not budget_path.is_file():
        errors.append("缺少 tests/agent-context-budget.json")
    else:
        budget = json.loads(budget_path.read_text(encoding="utf-8"))
        targets = {
            "mcp_gateway_rs_bytes": ROOT / "crates/apps/flow-api/src/routes/mcp_gateway.rs",
            "mcp_tools_ext_rs_bytes": ROOT / "crates/apps/flow-api/src/routes/mcp_tools_ext.rs",
            "flow_gate_mcp_main_bytes": ROOT / "crates/apps/flow-gate-mcp/src/main.rs",
        }
        limits = budget.get("limits", {})
        for key, path in targets.items():
            if not path.is_file():
                errors.append(f"预算目标文件不存在: {path}")
                continue
            size = path.stat().st_size
            limit = limits.get(key)
            if not isinstance(limit, int):
                errors.append(f"预算基线缺少整型键: {key}")
                continue
            if size > limit:
                errors.append(f"上下文预算超限 `{key}`: 当前 {size}B > 上限 {limit}B（请精简工具描述或显式评审上调）")
            else:
                print(f"[OK] {key}: {size}B / {limit}B")

    if errors:
        for e in errors:
            print(f"[FAIL] {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
