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

    gate_cargo = tomllib.loads(
        (ROOT / "crates/apps/flow-gate-mcp/Cargo.toml").read_text(encoding="utf-8")
    )
    gate_deps = set(gate_cargo.get("dependencies", {}).keys()) | set(
        gate_cargo.get("dev-dependencies", {}).keys()
    )
    if {"flow-api", "flow-engine", "flow-storage"} & gate_deps:
        errors.append("flow-gate-mcp 禁止反向依赖控制面/存储/执行面 crate")

    layer_rules = {
        "crates/protocol/flow-protocol/Cargo.toml": {
            "flow-domain", "flow-storage", "flow-harness", "flow-nodes", "flow-engine", "flow-api", "flow-worker",
        },
        "crates/domain/flow-domain/Cargo.toml": {
            "flow-storage", "flow-harness", "flow-nodes", "flow-engine", "flow-api", "flow-worker",
        },
        "crates/storage/flow-storage/Cargo.toml": {
            "flow-harness", "flow-nodes", "flow-engine", "flow-api", "flow-worker",
        },
    }
    for rel_manifest, forbidden in layer_rules.items():
        data = tomllib.loads((ROOT / rel_manifest).read_text(encoding="utf-8"))
        deps = set(data.get("dependencies", {}).keys()) | set(
            data.get("dev-dependencies", {}).keys()
        )
        hit = forbidden & deps
        if hit:
            errors.append(f"{rel_manifest} 违反分层红线依赖上层 crate: {sorted(hit)}")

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
    agents_files = [
        p for p in ROOT.rglob("AGENTS.md") if not any(part in SCAN_EXCLUDES for part in p.parts)
    ]
    if (ROOT / "AGENTS.md") not in agents_files:
        return ["缺少根目录 AGENTS.md"]
    for agents in agents_files:
        text = agents.read_text(encoding="utf-8")
        for match in re.finditer(r"\[[^\]]+\]\(([^)]+)\)", text):
            target = match.group(1).split("#", 1)[0]
            if not target or target.startswith(("http://", "https://", "mailto:", "file://")):
                continue
            if not (agents.parent / target).exists():
                rel = agents.relative_to(ROOT)
                errors.append(f"{rel} 链接目标不存在: {target}")
    return errors


def check_docs_bilingual_parity() -> list[str]:
    errors: list[str] = []
    docs_dir = ROOT / "docs"
    if not docs_dir.is_dir():
        return errors
    for path in docs_dir.glob("*.md"):
        if path.name.endswith(".en.md"):
            zh = docs_dir / path.name.replace(".en.md", ".md")
            if not zh.exists():
                errors.append(f"docs/{path.name} 缺少对应中文版 {zh.name}")
        else:
            en = docs_dir / f"{path.stem}.en.md"
            if not en.exists():
                errors.append(f"docs/{path.name} 缺少对应英文版 {en.name}")
    return errors


def main() -> int:
    errors: list[str] = []
    errors.extend(check_rs_line_budget())
    errors.extend(check_workspace_layering())
    errors.extend(check_clean_naming())
    errors.extend(check_agents_links())
    errors.extend(check_docs_bilingual_parity())

    if errors:
        for err in errors:
            print(f"[STATIC FAIL] {err}", file=sys.stderr)
        return 1

    print("[STATIC OK] 行数预算、分层红线、语义独立性、AGENTS.md 链接与双语文档成对校验全部通过")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
