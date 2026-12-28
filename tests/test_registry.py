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
    "flow.e2e.fake_llm": {
        "coverage": "conditional",
        "enabled": True,
        "command": ["tests/run_all.sh", "e2e"],
        "note": "全链路 E2E 测试（S1–S12：PG + 伪装 LLM HTTP + 外部 CLI 桥接 + 交互控制 + 管理 Agent）",
        "timeout_s": 1800,
    },
    "flow.e2e.split": {
        "coverage": "conditional",
        "enabled": True,
        "command": ["tests/run_all.sh", "e2e-split"],
        "note": "双进程隔离 E2E（独立 api + worker 通过 PG 租约与 LISTEN/NOTIFY 协作）",
        "timeout_s": 1800,
    },
    "flow.e2e.web": {
        "coverage": "conditional",
        "enabled": False,
        "command": ["tests/run_all.sh", "e2e-web"],
        "note": "可选 Playwright 真实浏览器 Web UI E2E 子套件（13 页面 + 故障态 UX + Studio 负向与 i18n）",
        "timeout_s": 1800,
    },
    "flow.e2e.faults": {
        "coverage": "conditional",
        "enabled": True,
        "command": ["tests/run_all.sh", "e2e-faults"],
        "note": "Fake LLM 多协议故障注入、重试退避、外部 CLI 隔离与安全边界矩阵（collect-all）",
        "timeout_s": 1800,
    },
    "flow.e2e.exhaustive": {
        "coverage": "conditional",
        "enabled": True,
        "command": ["tests/run_all.sh", "e2e-exhaustive"],
        "note": "全量 S1–S23 穷举 + 双进程 split + Worker SIGKILL 混沌 + 覆盖度矩阵",
        "timeout_s": 2400,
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
    "e2e": [
        "flow.e2e.fake_llm",
    ],
    "e2e-split": [
        "flow.e2e.split",
    ],
    "e2e-web": [
        "flow.e2e.web",
    ],
    "e2e-faults": [
        "flow.e2e.faults",
    ],
    "e2e-exhaustive": [
        "flow.e2e.exhaustive",
    ],
    "nightly": [
        "flow.unit.backend",
        "flow.integration.engine",
        "flow.security",
        "flow.release",
        "flow.e2e.fake_llm",
        "flow.e2e.split",
        "flow.e2e.faults",
    ],
    "release": [
        "flow.static",
        "flow.unit.backend",
        "flow.component.frontend",
        "flow.integration.engine",
        "flow.release",
        "flow.e2e.fake_llm",
        "flow.e2e.split",
        "flow.e2e.exhaustive",
    ],
}

CASE_INDEX: dict[str, str] = {
    "F-S01": "flow.static",
    "F-U01": "flow.unit.backend",
    "F-W01": "flow.component.frontend",
    "F-I01": "flow.integration.engine",
    "F-SEC": "flow.security",
    "F-REL": "flow.release",
    "F-E2E": "flow.e2e.fake_llm",
    "F-E2E-SPLIT": "flow.e2e.split",
    "F-E2E-WEB": "flow.e2e.web",
    "F-E2E-FAULTS": "flow.e2e.faults",
    "F-E2E-EXHAUSTIVE": "flow.e2e.exhaustive",
}
