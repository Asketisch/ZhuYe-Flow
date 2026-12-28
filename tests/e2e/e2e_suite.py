#!/usr/bin/env python3
"""
ZhuYe-Flow 模块化全链路端到端（E2E）测试编排器（基于伪装 LLM 离线基座）。

通过 `tests/e2e/lib/`（客户端、上下文、声明式 DAG 依赖解析器、多格式报告与诊断）
与 `tests/e2e/scenarios/`（S1–S12 独立场景模块）组织，支持按 `--scenario` / `--tag`
自动补齐前置依赖并输出 `e2e_report.json`、`junit.xml`、`summary.md` 与失败诊断包。
"""

from __future__ import annotations

import argparse
import sys
import time
import traceback
from pathlib import Path
from typing import Any

_HERE = Path(__file__).resolve().parent
if str(_HERE) not in sys.path:
    sys.path.insert(0, str(_HERE))

from lib.context import E2EContext  # noqa: E402
from lib.registry import resolve_scenarios  # noqa: E402
from lib.reporter import dump_failure_diagnostics, write_reports  # noqa: E402
from scenarios import ALL_SCENARIOS  # noqa: E402


def _split_csv(value: str | None) -> list[str]:
    if not value:
        return []
    return [item.strip() for item in value.split(",") if item.strip()]


def _list_scenarios() -> int:
    print("已注册的 ZhuYe-Flow 端到端场景：")
    for spec in ALL_SCENARIOS:
        deps = ", ".join(spec.depends_on) if spec.depends_on else "-"
        tags = ", ".join(spec.tags) if spec.tags else "-"
        print(f"  {spec.name:<38} tags=[{tags}] deps=[{deps}]")
        if spec.description:
            print(f"      {spec.description}")
    return 0


def run_suite(args: argparse.Namespace) -> int:
    selected_names = _split_csv(args.scenario)
    selected_tags = _split_csv(args.tag)
    collect_all = bool(getattr(args, "collect_all", False))
    try:
        plan = resolve_scenarios(ALL_SCENARIOS, selected_names or None, selected_tags or None)
    except ValueError as err:
        print(f"[E2E CONFIG ERROR] {err}", file=sys.stderr)
        return 2

    if not plan:
        print("[E2E CONFIG ERROR] 未匹配到任何场景（请检查 --scenario / --tag）", file=sys.stderr)
        return 2

    ctx = E2EContext(args)
    ctx.collect_all = collect_all
    report_dir = Path(args.report_dir) if args.report_dir else Path(args.workdir)
    results: list[dict[str, Any]] = []
    failed_names: set[str] = set()
    first_exc: BaseException | None = None
    total_t0 = time.monotonic()

    print(
        f"=== ZhuYe-Flow 端到端测试开始 (sfx={ctx.sfx}, scenarios={len(plan)}, "
        f"collect_all={collect_all}, base={args.base_url}, fake_llm={args.fake_llm_url}) ===",
        flush=True,
    )

    for idx, spec in enumerate(plan):
        broken_deps = [d for d in spec.depends_on if d in failed_names]
        if broken_deps:
            failed_names.add(spec.name)
            results.append(
                {
                    "name": spec.name,
                    "tags": list(spec.tags),
                    "description": spec.description,
                    "status": "skipped",
                    "elapsed_secs": 0.0,
                    "error": f"前置场景失败: {', '.join(broken_deps)}",
                }
            )
            continue

        t0 = time.monotonic()
        print(f"-> 运行场景 {spec.name} ...", flush=True)
        try:
            spec.fn(ctx)
        except BaseException as exc:  # noqa: BLE001
            elapsed = round(time.monotonic() - t0, 3)
            if first_exc is None:
                first_exc = exc
            failed_names.add(spec.name)
            tb_text = traceback.format_exc()
            entry: dict[str, Any] = {
                "name": spec.name,
                "tags": list(spec.tags),
                "description": spec.description,
                "status": "failed",
                "elapsed_secs": elapsed,
                "error_type": type(exc).__name__,
                "error": str(exc),
                "traceback": tb_text,
            }
            if hasattr(exc, "results"):
                entry["subcases"] = [r.to_dict() for r in getattr(exc, "results")]
            results.append(entry)
            diag_dir = dump_failure_diagnostics(report_dir, ctx, spec.name, exc)
            print(f"[FAIL] {spec.name} ({elapsed}s): {type(exc).__name__}: {exc}", file=sys.stderr, flush=True)
            print(f"       诊断信息已写入: {diag_dir}", file=sys.stderr, flush=True)
            if not collect_all:
                for rest in plan[idx + 1 :]:
                    results.append(
                        {
                            "name": rest.name,
                            "tags": list(rest.tags),
                            "description": rest.description,
                            "status": "skipped",
                            "elapsed_secs": 0.0,
                            "error": f"前置场景 {spec.name} 失败",
                        }
                    )
                break
            continue

        elapsed = round(time.monotonic() - t0, 3)
        results.append(
            {
                "name": spec.name,
                "tags": list(spec.tags),
                "description": spec.description,
                "status": "passed",
                "elapsed_secs": elapsed,
            }
        )
        print(f"[PASS] {spec.name} ({elapsed}s)", flush=True)

    total_elapsed = round(time.monotonic() - total_t0, 3)
    overall_status = "failed" if first_exc is not None else "passed"
    paths = write_reports(report_dir, ctx.sfx, overall_status, total_elapsed, results)

    if first_exc is not None:
        print(
            f"=== 端到端测试失败（失败场景 {len(failed_names)} 个，总耗时 {total_elapsed}s），摘要：{paths['summary']} ===",
            file=sys.stderr,
            flush=True,
        )
        return 1

    print(
        f"=== 全部 {len(results)} 个端到端场景通过，总耗时 {total_elapsed}s "
        f"（报告：{paths['json']} / {paths['junit']} / {paths['summary']}）===",
        flush=True,
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="ZhuYe-Flow 模块化端到端测试执行器")
    parser.add_argument("--list-scenarios", action="store_true", help="列出全部已注册场景与依赖")
    parser.add_argument("--base-url")
    parser.add_argument("--fake-llm-url")
    parser.add_argument("--zhuye-flow-bin")
    parser.add_argument("--database-url")
    parser.add_argument("--workdir")
    parser.add_argument("--report-dir", default=None, help="报告输出目录（默认与 --workdir 相同）")
    parser.add_argument("--static-enabled", action="store_true")
    parser.add_argument("--chaos-enabled", action="store_true", help="启用 Worker SIGKILL / 租约接管混沌测试")
    parser.add_argument("--collect-all", action="store_true", help="失败后继续跑完所有独立场景与子用例")
    parser.add_argument("--scenario", default=None, help="按名称选择场景（支持逗号分隔多选，自动补齐依赖）")
    parser.add_argument("--tag", default=None, help="按标签筛选场景（支持逗号分隔多选，自动补齐依赖）")
    return parser


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()
    if args.list_scenarios:
        return _list_scenarios()

    required = ("base_url", "fake_llm_url", "zhuye_flow_bin", "database_url", "workdir")
    missing = [f"--{k.replace('_', '-')}" for k in required if not getattr(args, k)]
    if missing:
        parser.error(f"缺少必填参数: {', '.join(missing)}")
    return run_suite(args)


if __name__ == "__main__":
    raise SystemExit(main())
