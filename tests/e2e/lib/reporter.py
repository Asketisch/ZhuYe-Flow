"""E2E 多格式报告生成（JSON / JUnit XML / Markdown）与失败现场诊断导出。"""

from __future__ import annotations

import json
import traceback
import xml.etree.ElementTree as ET
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from .context import E2EContext


def write_reports(
    report_dir: Path,
    sfx: str,
    status: str,
    total_elapsed_secs: float,
    results: list[dict[str, Any]],
) -> dict[str, Path]:
    """同时写出 ``e2e_report.json``、``junit.xml`` 与 ``summary.md``。"""
    report_dir.mkdir(parents=True, exist_ok=True)
    generated_at = datetime.now(timezone.utc).isoformat()

    json_path = report_dir / "e2e_report.json"
    junit_path = report_dir / "junit.xml"
    md_path = report_dir / "summary.md"

    passed = sum(1 for r in results if r["status"] == "passed")
    failed = sum(1 for r in results if r["status"] == "failed")
    skipped = sum(1 for r in results if r["status"] == "skipped")

    payload = {
        "schema": "zhuye-e2e-report/1",
        "generated_at": generated_at,
        "status": status,
        "sfx": sfx,
        "total_elapsed_secs": round(total_elapsed_secs, 3),
        "counts": {
            "total": len(results),
            "passed": passed,
            "failed": failed,
            "skipped": skipped,
        },
        "scenarios": results,
    }
    json_path.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")

    # JUnit XML
    suite = ET.Element(
        "testsuite",
        attrib={
            "name": "zhuye-flow-e2e",
            "tests": str(len(results)),
            "failures": str(failed),
            "skipped": str(skipped),
            "time": f"{total_elapsed_secs:.3f}",
            "timestamp": generated_at,
        },
    )
    for r in results:
        tc = ET.SubElement(
            suite,
            "testcase",
            attrib={
                "classname": "zhuye.e2e",
                "name": r["name"],
                "time": f"{float(r.get('elapsed_secs', 0.0)):.3f}",
            },
        )
        if r["status"] == "failed":
            fail = ET.SubElement(
                tc,
                "failure",
                attrib={
                    "type": r.get("error_type", "AssertionError"),
                    "message": str(r.get("error", "E2E scenario failed"))[:500],
                },
            )
            fail.text = r.get("traceback") or str(r.get("error", ""))
        elif r["status"] == "skipped":
            ET.SubElement(tc, "skipped", attrib={"message": str(r.get("error", "skipped"))})

    tree = ET.ElementTree(suite)
    ET.indent(tree, space="  ")
    tree.write(junit_path, encoding="utf-8", xml_declaration=True)

    # Markdown Summary
    lines = [
        "# ZhuYe-Flow 端到端测试报告",
        "",
        f"- **总体状态**: `{status}`",
        f"- **运行后缀 (sfx)**: `{sfx}`",
        f"- **生成时间 (UTC)**: `{generated_at}`",
        f"- **统计**: 共 {len(results)} 项 · 通过 {passed} · 失败 {failed} · 跳过 {skipped} · 总耗时 {total_elapsed_secs:.3f}s",
        "",
        "| 场景 | 标签 | 状态 | 耗时 (s) | 说明/错误 |",
        "|---|---|---|---|---|",
    ]
    for r in results:
        tags = ", ".join(r.get("tags", [])) or "-"
        icon = {"passed": "PASS", "failed": "FAIL", "skipped": "SKIP"}.get(r["status"], r["status"])
        note = str(r.get("error") or r.get("description") or "").replace("\n", " ").replace("|", "\\|")
        lines.append(
            f"| `{r['name']}` | `{tags}` | **{icon}** | {float(r.get('elapsed_secs', 0.0)):.3f} | {note[:160]} |"
        )
    if failed > 0:
        lines.extend(["", "> 失败现场诊断文件已保存至 `diagnostics/` 子目录。"])
    md_path.write_text("\n".join(lines) + "\n", encoding="utf-8")

    return {"json": json_path, "junit": junit_path, "summary": md_path}


def dump_failure_diagnostics(
    report_dir: Path,
    ctx: E2EContext,
    scenario_name: str,
    exc: BaseException,
) -> Path:
    """失败时抓取 Fake LLM 完整请求轨迹与失败上下文写入 ``diagnostics/<scenario>/``。"""
    diag_dir = report_dir / "diagnostics" / scenario_name
    diag_dir.mkdir(parents=True, exist_ok=True)

    try:
        fake_reqs = ctx.get_fake_requests()
    except Exception as fetch_err:  # noqa: BLE001
        fake_reqs = [{"fetch_error": str(fetch_err)}]

    (diag_dir / "fake_llm_requests.json").write_text(
        json.dumps(fake_reqs, ensure_ascii=False, indent=2),
        encoding="utf-8",
    )

    # 仅保留非敏感标识符，避免诊断包泄漏 JWT / PAT 明文
    safe_state = {
        k: v
        for k, v in ctx.state.items()
        if not any(secret_key in k.lower() for secret_key in ("jwt", "token", "secret", "password"))
    }
    failure_ctx = {
        "scenario": scenario_name,
        "error_type": type(exc).__name__,
        "error": str(exc),
        "traceback": traceback.format_exc(),
        "sfx": ctx.sfx,
        "base_url": ctx.args.base_url,
        "fake_llm_url": ctx.args.fake_llm_url,
        "state": safe_state,
    }
    if hasattr(exc, "results"):
        failure_ctx["subcases"] = [r.to_dict() for r in getattr(exc, "results")]
    (diag_dir / "failure_context.json").write_text(
        json.dumps(failure_ctx, ensure_ascii=False, indent=2),
        encoding="utf-8",
    )
    return diag_dir
