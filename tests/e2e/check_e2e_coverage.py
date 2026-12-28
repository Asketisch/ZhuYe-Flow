#!/usr/bin/env python3
"""ZhuYe-Flow E2E 静态覆盖度守卫（反漏测检查器）。

扫描仓库真实有限集合（枚举变体、执行器、内置 SOP 模板、API 路由模块、前端页面），
核对 `tests/e2e/`（Python 场景 + Playwright 用例）覆盖情况并输出 `coverage_matrix.md` 与 `coverage_matrix.json`。
"""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
E2E_DIR = ROOT / "tests" / "e2e"


def _camel_to_snake(name: str) -> str:
    s1 = re.sub("(.)([A-Z][a-z]+)", r"\1_\2", name)
    return re.sub("([a-z0-9])([A-Z])", r"\1_\2", s1).lower()


def _extract_enum_variants(path: Path, enum_name: str) -> list[str]:
    text = path.read_text(encoding="utf-8")
    m = re.search(rf"pub\s+enum\s+{re.escape(enum_name)}\s*\{{", text)
    if not m:
        return []
    start = m.end()
    depth = 1
    idx = start
    while idx < len(text) and depth > 0:
        ch = text[idx]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        idx += 1
    body = text[start : idx - 1]
    variants: list[str] = []
    inner_depth = 0
    for line in body.splitlines():
        stripped = line.strip()
        if inner_depth == 0 and stripped and not stripped.startswith("//") and not stripped.startswith("#["):
            vm = re.match(r"^([A-Z][A-Za-z0-9_]*)\b", stripped)
            if vm:
                variants.append(vm.group(1))
        inner_depth += stripped.count("{") - stripped.count("}")
    return variants


def _extract_failure_reason_strs(path: Path) -> list[str]:
    text = path.read_text(encoding="utf-8")
    m = re.search(r"impl\s+FailureReason\s*\{.*?pub fn as_str.*?match self \{(.*?)\n        \}", text, re.DOTALL)
    if not m:
        return []
    return re.findall(r'=>\s*"([^"]+)"', m.group(1))


def _load_e2e_corpus() -> tuple[str, str]:
    py_parts = []
    for p in (E2E_DIR / "scenarios").glob("*.py"):
        py_parts.append(p.read_text(encoding="utf-8"))
    for p in (E2E_DIR / "lib").glob("*.py"):
        py_parts.append(p.read_text(encoding="utf-8"))
    web_parts = []
    for p in (E2E_DIR / "web" / "tests").glob("*.ts"):
        web_parts.append(p.read_text(encoding="utf-8"))
    return "\n".join(py_parts).lower(), "\n".join(web_parts).lower()


def build_coverage_report() -> dict:
    py_corpus, web_corpus = _load_e2e_corpus()

    checks: list[dict] = []

    def add_group(group: str, items: list[str], matcher) -> None:
        covered = []
        missing = []
        for item in items:
            if matcher(item):
                covered.append(item)
            else:
                missing.append(item)
        checks.append(
            {
                "group": group,
                "total": len(items),
                "covered": len(covered),
                "missing": missing,
                "items_covered": covered,
            }
        )

    ir_rs = ROOT / "crates/protocol/flow-protocol/src/ir.rs"
    mgr_rs = ROOT / "crates/protocol/flow-protocol/src/manager.rs"
    obs_rs = ROOT / "crates/protocol/flow-protocol/src/observability.rs"
    exec_rs = ROOT / "crates/protocol/flow-protocol/src/executor_config.rs"

    add_group(
        "EdgeCondition",
        _extract_enum_variants(ir_rs, "EdgeCondition"),
        lambda v: _camel_to_snake(v) in py_corpus or v.lower() in py_corpus,
    )
    add_group(
        "NodeErrorStrategy",
        _extract_enum_variants(ir_rs, "NodeErrorStrategy"),
        lambda v: _camel_to_snake(v) in py_corpus,
    )
    add_group(
        "JoinRule",
        _extract_enum_variants(ir_rs, "JoinRule"),
        lambda v: _camel_to_snake(v) in py_corpus,
    )
    add_group(
        "ManagerDecisionAction",
        _extract_enum_variants(mgr_rs, "ManagerDecisionAction"),
        lambda v: _camel_to_snake(v) in py_corpus,
    )
    add_group(
        "ModelApiProtocol",
        _extract_enum_variants(exec_rs, "ModelApiProtocol"),
        lambda v: _camel_to_snake(v) in py_corpus or v.lower().replace("compat", "") in py_corpus,
    )
    add_group(
        "FailureReason (as_str)",
        _extract_failure_reason_strs(obs_rs),
        lambda s: s in py_corpus,
    )

    executors = [
        "shell",
        "http",
        "git",
        "artifact",
        "transform",
        "toolhub_exec",
        "toolhub_verify",
        "toolhub_publish",
        "toolhub_bind",
        "agent",
        "join",
        "approval",
        "sub_flow",
    ]
    add_group("NodeExecutors & Kinds", executors, lambda e: e in py_corpus)

    sop_files = sorted(p.name for p in (ROOT / "templates/sops").glob("*.toml"))
    add_group("Builtin SOP Templates", sop_files, lambda _: "templates/sops" in py_corpus or "sops_dir" in py_corpus)

    web_pages = sorted(p.stem for p in (ROOT / "web/src/pages").glob("*.tsx"))
    add_group(
        "Web Pages (Playwright)",
        web_pages,
        lambda pg: pg.lower() in web_corpus or pg.removesuffix("Page").lower() in web_corpus,
    )

    return {"schema": "zhuye-e2e-coverage/1", "groups": checks}


def render_markdown(report: dict) -> str:
    lines = [
        "# ZhuYe-Flow 端到端测试静态覆盖度矩阵",
        "",
        "| 维度 | 已覆盖 | 总数 | 覆盖率 | 未覆盖项 |",
        "|---|---:|---:|---:|---|",
    ]
    for g in report["groups"]:
        total = g["total"]
        cov = g["covered"]
        pct = f"{(cov / total * 100):.0f}%" if total else "100%"
        miss = ", ".join(f"`{m}`" for m in g["missing"]) if g["missing"] else "-"
        lines.append(f"| **{g['group']}** | {cov} | {total} | {pct} | {miss} |")
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description="生成 ZhuYe-Flow E2E 静态覆盖度矩阵")
    parser.add_argument("--report-dir", default=None, help="输出目录")
    parser.add_argument("--strict", action="store_true", help="核心组存在未覆盖项时返回非零退出码")
    args = parser.parse_args()

    report = build_coverage_report()
    md = render_markdown(report)
    print(md)

    if args.report_dir:
        out_dir = Path(args.report_dir)
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "coverage_matrix.json").write_text(
            json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8"
        )
        (out_dir / "coverage_matrix.md").write_text(md, encoding="utf-8")

    if args.strict:
        strict_groups = {"EdgeCondition", "NodeErrorStrategy", "JoinRule", "ModelApiProtocol", "NodeExecutors & Kinds"}
        bad = [g for g in report["groups"] if g["group"] in strict_groups and g["missing"]]
        if bad:
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
