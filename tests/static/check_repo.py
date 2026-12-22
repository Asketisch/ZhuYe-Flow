#!/usr/bin/env python3
"""ZhuYe-Flow 静态审查脚本。

检查内容：
1. 自有 .rs 文件行数严格 <= 500 行；
2. 架构边界防复燃：
   - flow-api 严禁依赖 flow-engine / flow-nodes / flow-harness；
   - flow-worker 严禁依赖 flow-api；
3. zhuye-agent 子模块禁止被列入根 Cargo.toml workspace.members；
4. 仓库文档、代码与模板保持语义独立，不出现外部参考或原型系统专有名称；
5. AGENTS.md 引用的本地文件链接均真实存在。
"""

from __future__ import annotations

import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
MAX_RS_LINES = 500

# 通过字符拼接避免脚本自身字面量包含被禁关键词
FORBIDDEN_TOKENS = (
    "loop" + "forge",
    "aiwork" + "flow",
)

SCAN_EXCLUDES = {
    ".git",
    "target",
    "node_modules",
    "dist",
    "zhuye-agent",
    ".test-results",
    "test-results",
    "web-report",
    "__pycache__",
}


def check_rs_line_budget() -> list[str]:
    errors: list[str] = []
    for path in (ROOT / "crates").rglob("*.rs"):
        line_count = len(path.read_text(encoding="utf-8").splitlines())
        if line_count > MAX_RS_LINES:
            rel = path.relative_to(ROOT)
            errors.append(f"{rel} 行数 {line_count} 超过上限 {MAX_RS_LINES}")
    return errors


def check_workspace_layering() -> list[str]:
    errors: list[str] = []
    root_cargo = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    members = root_cargo.get("workspace", {}).get("members", [])
    for m in members:
        if m.startswith("zhuye-agent"):
            errors.append(f"zhuye-agent 子模块禁止列入 workspace.members: {m}")

    api_cargo = tomllib.loads(
        (ROOT / "crates/apps/flow-api/Cargo.toml").read_text(encoding="utf-8")
    )
    api_deps = set(api_cargo.get("dependencies", {}).keys()) | set(
        api_cargo.get("dev-dependencies", {}).keys()
    )
    forbidden_api_deps = {"flow-engine", "flow-nodes", "flow-harness"} & api_deps
    if forbidden_api_deps:
        errors.append(f"flow-api 越层依赖执行面 crate: {sorted(forbidden_api_deps)}")

    worker_cargo = tomllib.loads(
        (ROOT / "crates/apps/flow-worker/Cargo.toml").read_text(encoding="utf-8")
    )
    worker_deps = set(worker_cargo.get("dependencies", {}).keys()) | set(
        worker_cargo.get("dev-dependencies", {}).keys()
    )
    if "flow-api" in worker_deps:
        errors.append("flow-worker 禁止依赖 flow-api")

    return errors


def check_clean_naming() -> list[str]:
    errors: list[str] = []
    for path in ROOT.rglob("*"):
        if path.is_dir():
            continue
        if any(part in SCAN_EXCLUDES for part in path.parts):
            continue
        if path.suffix in {".png", ".jpg", ".ico", ".woff", ".woff2", ".lock"}:
            continue
        try:
            text = path.read_text(encoding="utf-8").lower()
        except (UnicodeDecodeError, OSError):
            continue
        for token in FORBIDDEN_TOKENS:
            if token in text:
                rel = path.relative_to(ROOT)
                errors.append(f"{rel} 包含禁止出现的外部原型名称")
                break
    return errors


def check_agents_links() -> list[str]:
    errors: list[str] = []
    agents = ROOT / "AGENTS.md"
    if not agents.exists():
        return ["缺少根目录 AGENTS.md"]
    text = agents.read_text(encoding="utf-8")
    for match in re.finditer(r"\[[^\]]+\]\(([^)]+)\)", text):
        target = match.group(1)
        if target.startswith(("http://", "https://", "#")):
            continue
        if not (ROOT / target).exists():
            errors.append(f"AGENTS.md 链接目标不存在: {target}")
    return errors


def main() -> int:
    errors: list[str] = []
    errors.extend(check_rs_line_budget())
    errors.extend(check_workspace_layering())
    errors.extend(check_clean_naming())
    errors.extend(check_agents_links())

    if errors:
        for err in errors:
            print(f"[STATIC FAIL] {err}", file=sys.stderr)
        return 1

    print("[STATIC OK] 行数预算、分层红线、语义独立性与 AGENTS.md 校验全部通过")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
