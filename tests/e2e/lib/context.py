"""端到端测试共享运行上下文与常用操作辅助方法。"""

from __future__ import annotations

import argparse
import os
import subprocess
import time
import uuid
from typing import Any

from .client import ApiClient, E2EFailure, pretty


class E2EContext:
    """跨场景共享的 API/Mock 客户端、随机后缀、状态字典与轮询/CLI 辅助方法。"""

    def __init__(self, args: argparse.Namespace) -> None:
        self.args = args
        self.api = ApiClient(args.base_url)
        self.mock = ApiClient(args.fake_llm_url)
        self.sfx = uuid.uuid4().hex[:8]
        self.collect_all: bool = bool(getattr(args, "collect_all", False))
        self.state: dict[str, Any] = {}

    def reset_fake_llm(self, rules: list[dict[str, Any]] | None = None) -> None:
        self.mock.json("POST", "/_mock/reset", {"clear_rules": True})
        if rules:
            self.mock.json("POST", "/_mock/scenario", {"mode": "replace", "rules": rules})

    def get_fake_requests(self, since: int = 0) -> list[dict[str, Any]]:
        return self.mock.json("GET", f"/_mock/requests?since={since}")["requests"]

    def assert_no_secret_leak(self, secrets: list[str], blobs: list[Any], label: str) -> None:
        """断言任何可观测出口（事件/日志/报错/产物）均未泄漏敏感密钥明文。"""
        for s in secrets:
            if not s or len(s) < 6:
                continue
            for idx, b in enumerate(blobs):
                text = b if isinstance(b, str) else pretty(b, limit=200_000)
                if s in text:
                    raise E2EFailure(f"[{label}] 检测到敏感凭据明文泄漏（出口 #{idx}）")

    def poll_run_status(
        self,
        run_id: str,
        token: str,
        target_statuses: tuple[str, ...] = ("succeeded",),
        timeout_secs: float = 45.0,
    ) -> dict[str, Any]:
        deadline = time.time() + timeout_secs
        last_detail: dict[str, Any] = {}
        while time.time() < deadline:
            detail = self.api.json("GET", f"/api/v1/runs/{run_id}", token=token)
            last_detail = detail
            status = detail["run"]["status"]
            if status in target_statuses:
                return detail
            if status in ("failed", "cancelled") and status not in target_statuses:
                raise E2EFailure(
                    f"Run {run_id} 意外终止 status={status}: "
                    f"err={detail['run'].get('error_message')} detail={pretty(detail)}"
                )
            time.sleep(0.35)
        raise E2EFailure(
            f"Run {run_id} 在 {timeout_secs}s 内未到达状态 {target_statuses}，最后状态={pretty(last_detail)}"
        )

    def poll_sandbox_ready(self, sbx_id: str, token: str, timeout_secs: float = 20.0) -> dict[str, Any]:
        deadline = time.time() + timeout_secs
        last: dict[str, Any] = {}
        while time.time() < deadline:
            last = self.api.json("GET", f"/api/v1/sandboxes/{sbx_id}", token=token)
            if last.get("status") == "ready":
                return last
            if last.get("status") == "error":
                raise E2EFailure(f"Sandbox {sbx_id} 进入错误状态: {pretty(last)}")
            time.sleep(0.25)
        raise E2EFailure(f"Sandbox {sbx_id} 超时未就绪: {pretty(last)}")

    def create_and_run_workflow(
        self,
        toml_src: str,
        token: str,
        project_id: str | None = None,
        inputs: dict[str, Any] | None = None,
        skip_preflight: bool = True,
        extra: dict[str, Any] | None = None,
    ) -> tuple[dict[str, Any], dict[str, Any]]:
        """一步完成工作流发布与触发运行，减少场景样板代码。"""
        pid = project_id or self.state["project_id"]
        wf = self.api.json(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": toml_src, "publish": True},
            token=token,
        )
        payload: dict[str, Any] = {"skip_preflight": skip_preflight}
        if inputs is not None:
            payload["inputs"] = inputs
        if extra:
            payload.update(extra)
        run = self.api.json(
            "POST",
            f"/api/v1/workflows/{wf['id']}/runs",
            payload,
            token=token,
        )
        return wf, run

    def list_run_events(self, run_id: str, token: str, limit: int = 500) -> list[dict[str, Any]]:
        res = self.api.json(
            "GET",
            f"/api/v1/runs/{run_id}/events?format=json&limit={limit}",
            token=token,
        )
        return list(res.get("items", []))

    def run_cli(
        self,
        cli_args: list[str],
        stdin_text: str | None = None,
        timeout: float = 30.0,
    ) -> subprocess.CompletedProcess[str]:
        cmd = [self.args.zhuye_flow_bin, *cli_args]
        proc = subprocess.run(
            cmd,
            input=stdin_text,
            text=True,
            capture_output=True,
            timeout=timeout,
            env=os.environ.copy(),
        )
        if proc.returncode != 0:
            raise E2EFailure(
                f"CLI `{' '.join(cmd)}` 失败 (code={proc.returncode}):\n"
                f"stdout={proc.stdout}\nstderr={proc.stderr}"
            )
        return proc
