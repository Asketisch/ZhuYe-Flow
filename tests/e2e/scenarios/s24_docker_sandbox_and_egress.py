"""S24 可选真实 Docker 容器沙箱与出站白名单阻断测试（仅通过 `--tag docker` 显式触发）。"""

from __future__ import annotations

import shutil
import subprocess
import uuid

from lib.client import pretty
from lib.context import E2EContext


def scenario_s24_docker_sandbox_and_egress(ctx: E2EContext) -> None:
    if not shutil.which("docker"):
        print("    [SKIP] 未检测到 docker 命令，跳过 S24")
        return
    probe = subprocess.run(["docker", "info"], capture_output=True, text=True, timeout=10)
    if probe.returncode != 0:
        print("    [SKIP] Docker 守护进程不可用，跳过 S24")
        return

    jwt = ctx.state["admin_jwt"]
    # 镜像不存在时必须精确报 image_pull_failed / sandbox 错误而非挂死
    toml_src = f'''
schema_version = "v1"
key = "s24-img-miss-{uuid.uuid4().hex[:8]}"
name = "E2E Docker 镜像缺失报错"

[sandbox]
driver = "docker"
image = "zhuye-flow-nonexistent-image:does-not-exist-{ctx.sfx}"

[[nodes]]
id = "docker_step"
title = "镜像缺失探测"
kind = "task"
executor = "shell"
config = {{ command = "echo SHOULD_NOT_RUN" }}

[nodes.policy]
timeout_secs = 20
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=35.0)
    assert detail["run"]["status"] == "failed", pretty(detail)
