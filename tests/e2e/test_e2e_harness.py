"""端到端测试基座离线单元测试：依赖拓扑解析、标签筛选、多格式报告与失败诊断导出。"""

from __future__ import annotations

import argparse
import json
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch

_HERE = Path(__file__).resolve().parent
if str(_HERE) not in sys.path:
    sys.path.insert(0, str(_HERE))

from lib.context import E2EContext  # noqa: E402
from lib.registry import ScenarioSpec, resolve_scenarios  # noqa: E402
from lib.reporter import dump_failure_diagnostics, write_reports  # noqa: E402
from scenarios import ALL_SCENARIOS  # noqa: E402


def _noop(_: E2EContext) -> None:
    return None


class E2EHarnessUnitTests(unittest.TestCase):
    def test_all_registered_scenarios_have_valid_dag(self) -> None:
        ordered = resolve_scenarios(ALL_SCENARIOS)
        self.assertEqual(len(ordered), 12)
        names = [s.name for s in ordered]
        self.assertIn("S10_interactive_dag_controls", names)
        self.assertIn("S11_manager_agent_buffered_reports", names)
        self.assertIn("S12_pricing_endpoint_ws_subflow", names)
        # 依赖必须出现在依赖者之前
        pos = {name: i for i, name in enumerate(names)}
        for spec in ordered:
            for dep in spec.depends_on:
                self.assertLess(pos[dep], pos[spec.name], f"{dep} 应先于 {spec.name}")

    def test_resolve_scenario_expands_dependencies_and_tags(self) -> None:
        selected = resolve_scenarios(ALL_SCENARIOS, selected_names=["S12_pricing_endpoint_ws_subflow"])
        self.assertEqual(
            [s.name for s in selected],
            [
                "S2_auth_rbac_and_git_repo",
                "S3_zhuye_native_openai_multi_turn",
                "S12_pricing_endpoint_ws_subflow",
            ],
        )

        tagged = resolve_scenarios(ALL_SCENARIOS, selected_tags=["manager"])
        self.assertEqual(
            [s.name for s in tagged],
            [
                "S2_auth_rbac_and_git_repo",
                "S11_manager_agent_buffered_reports",
            ],
        )

    def test_resolve_detects_unknown_and_cycle_and_missing_dep(self) -> None:
        with self.assertRaisesRegex(ValueError, "未知场景"):
            resolve_scenarios(ALL_SCENARIOS, selected_names=["S99_nonexistent"])

        cyclic = [
            ScenarioSpec(name="A", fn=_noop, depends_on=("B",)),
            ScenarioSpec(name="B", fn=_noop, depends_on=("A",)),
        ]
        with self.assertRaisesRegex(ValueError, "循环依赖"):
            resolve_scenarios(cyclic)

        dangling = [ScenarioSpec(name="A", fn=_noop, depends_on=("MISSING",))]
        with self.assertRaisesRegex(ValueError, "不存在"):
            resolve_scenarios(dangling)

    def test_write_reports_and_failure_diagnostics(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            report_dir = Path(tmp)
            results = [
                {
                    "name": "S1_ok",
                    "tags": ["smoke"],
                    "description": "health",
                    "status": "passed",
                    "elapsed_secs": 0.42,
                },
                {
                    "name": "S2_boom",
                    "tags": ["core"],
                    "description": "auth",
                    "status": "failed",
                    "elapsed_secs": 1.25,
                    "error_type": "E2EFailure",
                    "error": "boom | pipe",
                    "traceback": "Traceback: boom",
                },
                {
                    "name": "S3_skip",
                    "tags": ["llm"],
                    "description": "llm",
                    "status": "skipped",
                    "elapsed_secs": 0.0,
                    "error": "前置场景 S2_boom 失败",
                },
            ]
            paths = write_reports(report_dir, "deadbeef", "failed", 1.67, results)
            data = json.loads(paths["json"].read_text(encoding="utf-8"))
            self.assertEqual(data["schema"], "zhuye-e2e-report/1")
            self.assertEqual(data["status"], "failed")
            self.assertEqual(data["counts"], {"total": 3, "passed": 1, "failed": 1, "skipped": 1})

            root = ET.fromstring(paths["junit"].read_text(encoding="utf-8"))
            self.assertEqual(root.attrib["tests"], "3")
            self.assertEqual(root.attrib["failures"], "1")
            self.assertEqual(root.attrib["skipped"], "1")

            summary = paths["summary"].read_text(encoding="utf-8")
            self.assertIn("S2_boom", summary)
            self.assertIn("diagnostics/", summary)

            args = argparse.Namespace(
                base_url="http://127.0.0.1:18080",
                fake_llm_url="http://127.0.0.1:18081",
            )
            ctx = E2EContext(args)
            ctx.state = {
                "project_id": "proj-1",
                "admin_jwt": "secret-jwt-should-not-leak",
                "pat_token": "zf_pat_should_not_leak",
            }
            with patch.object(ctx, "get_fake_requests", return_value=[{"endpoint": "openai"}]):
                diag_dir = dump_failure_diagnostics(
                    report_dir, ctx, "S2_boom", AssertionError("sample fail")
                )

            reqs = json.loads((diag_dir / "fake_llm_requests.json").read_text(encoding="utf-8"))
            self.assertEqual(len(reqs), 1)
            fctx = json.loads((diag_dir / "failure_context.json").read_text(encoding="utf-8"))
            self.assertEqual(fctx["state"], {"project_id": "proj-1"})
            self.assertNotIn("admin_jwt", fctx["state"])
            self.assertNotIn("pat_token", fctx["state"])


if __name__ == "__main__":
    unittest.main()
