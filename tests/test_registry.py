"""ZhuYe-Flow 测试任务注册表与四层选集定义。"""

from __future__ import annotations

TASKS: dict[str, dict] = {
    "shared.harness": {
        "builtin": "shared.harness",
        "note": "测试基座自检：Python / Cargo / Node 工具链与仓库可写性",
    },
    "flow.static": {
        "command": ["tests/run_all.sh", "static"],
        "note": "静态检查：cargo fmt + 文件行数上限 + 架构边界 + 命名独立性 + AGENTS 链接",
        "timeout_s": 900,
    },
    "flow.unit.backend": {
        "command": ["tests/run_all.sh", "backend"],
        "note": "后端单元测试与 clippy 检查（ZHUYE_MODEL=mock 全离线）",
        "timeout_s": 1800,
        "env": {"ZHUYE_MODEL": "mock"},
    },
    "flow.component.frontend": {
        "command": ["tests/run_all.sh", "frontend"],
        "note": "React 19 Web 前台类型检查与 Vitest 单元测试",
        "timeout_s": 900,
    },
    "flow.integration.engine": {
        "coverage": "conditional",
        "enabled": True,
        "command": ["tests/run_all.sh", "integration"],
        "note": "PostgreSQL + MockHarness + API/Worker 全链路持久化集成测试",
        "timeout_s": 1800,
        "env": {"ZHUYE_MODEL": "mock"},
    },
    "flow.security": {
        "coverage": "conditional",
        "enabled": True,
        "command": ["tests/run_all.sh", "security"],
        "note": "RBAC、AES-GCM 凭据保险箱与外部 CLI 环境清洗安全测试",
        "timeout_s": 900,
        "env": {"ZHUYE_MODEL": "mock"},
    },
    "flow.release": {
        "coverage": "conditional",
        "enabled": True,
        "command": ["tests/run_all.sh", "release"],
        "note": "Docker Compose 配置、SOP 模板校验与前后端发布构建检验",
        "timeout_s": 1800,
    },
}

SUITES: dict[str, list[str]] = {
    "pr": [
        "flow.static",
        "flow.unit.backend",
        "flow.component.frontend",
    ],
    "smoke": [
        "flow.static",
        "flow.unit.backend",
    ],
    "main": [
        "flow.static",
        "flow.unit.backend",
        "flow.component.frontend",
        "flow.integration.engine",
        "flow.security",
    ],
    "nightly": [
        "flow.unit.backend",
        "flow.integration.engine",
        "flow.security",
        "flow.release",
    ],
    "release": [
        "flow.static",
        "flow.unit.backend",
        "flow.component.frontend",
        "flow.integration.engine",
        "flow.release",
    ],
}

CASE_INDEX: dict[str, str] = {
    "F-S01": "flow.static",
    "F-U01": "flow.unit.backend",
    "F-W01": "flow.component.frontend",
    "F-I01": "flow.integration.engine",
    "F-SEC": "flow.security",
    "F-REL": "flow.release",
}
