"""ZhuYe-Flow 声明式全链路 E2E 场景注册清单（S1–S12）。"""

from __future__ import annotations

from lib.registry import ScenarioSpec

from .s01_s02_foundation import (
    scenario_s1_health_and_web_bundle,
    scenario_s2_auth_rbac_and_git_repo,
)
from .s03_s04_native_llm import (
    scenario_s3_zhuye_native_openai_multi_turn_tools,
    scenario_s4_multi_protocol_anthropic_and_ollama,
)
from .s05_s06_rework_extcli import (
    scenario_s5_rework_approval_reject_and_finally,
    scenario_s6_external_cli_harness_and_gate_mcp,
)
from .s07_s08_platform import (
    scenario_s7_persistent_sandbox_ide,
    scenario_s8_collaboration_ops_runner_mcp_and_cli,
)
from .s09_control_flow import scenario_s9_self_loop_route_label_join_and_cancel
from .s10_interactive_dag import scenario_s10_interactive_dag_controls
from .s11_manager_agent import scenario_s11_manager_agent_buffered_reports
from .s12_parity_endpoints import scenario_s12_pricing_endpoint_ws_subflow

ALL_SCENARIOS: list[ScenarioSpec] = [
    ScenarioSpec(
        name="S1_health_and_web_bundle",
        fn=scenario_s1_health_and_web_bundle,
        depends_on=(),
        tags=("core", "smoke"),
        description="健康检查、OpenAPI 清单与前端 Vite 静态资源托管校验",
    ),
    ScenarioSpec(
        name="S2_auth_rbac_and_git_repo",
        fn=scenario_s2_auth_rbac_and_git_repo,
        depends_on=(),
        tags=("core", "smoke"),
        description="认证/Refresh/PAT、项目 RBAC 越权拦截、Host Trust 与本地 Git 仓库校验",
    ),
    ScenarioSpec(
        name="S3_zhuye_native_openai_multi_turn",
        fn=scenario_s3_zhuye_native_openai_multi_turn_tools,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "llm"),
        description="真实 ZhuYeNativeHarness 4 轮 OpenAI SSE 工具闭环、Preview 与 AI Eval",
    ),
    ScenarioSpec(
        name="S4_multi_protocol_anthropic_ollama",
        fn=scenario_s4_multi_protocol_anthropic_and_ollama,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "llm"),
        description="Anthropic /v1/messages SSE 与 Ollama /api/chat NDJSON 多协议路由",
    ),
    ScenarioSpec(
        name="S5_rework_approval_reject_finally",
        fn=scenario_s5_rework_approval_reject_and_finally,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "interactive"),
        description="跨节点返工环、人工审批驳回/放行与 finally_nodes 收尾产物",
    ),
    ScenarioSpec(
        name="S6_external_cli_and_gate_mcp",
        fn=scenario_s6_external_cli_harness_and_gate_mcp,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "extcli"),
        description="外部 CLI Harness 沙箱执行、加密凭据透传与 flow-gate-mcp stdio 桥接",
    ),
    ScenarioSpec(
        name="S7_persistent_sandbox_ide",
        fn=scenario_s7_persistent_sandbox_ide,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("platform",),
        description="常驻沙盒生命周期（创建/就绪/读写/Exec/Reset/删除）",
    ),
    ScenarioSpec(
        name="S8_collab_ops_runner_mcp_cli",
        fn=scenario_s8_collaboration_ops_runner_mcp_and_cli,
        depends_on=("S2_auth_rbac_and_git_repo", "S3_zhuye_native_openai_multi_turn"),
        tags=("platform",),
        description="Issue 派发/MR、调度/Webhook/Bot/Room、市场/AI 工作台、Runner/MCP/CLI",
    ),
    ScenarioSpec(
        name="S9_self_loop_route_join_cancel",
        fn=scenario_s9_self_loop_route_label_join_and_cancel,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "control"),
        description="Agent 内部自纠错循环、RouteLabel 分支/Join 汇合与运行取消",
    ),
    ScenarioSpec(
        name="S10_interactive_dag_controls",
        fn=scenario_s10_interactive_dag_controls,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "interactive"),
        description="静态/动态断点、结构化表单、variables_patch、RollbackGit 回跳与立即暂停",
    ),
    ScenarioSpec(
        name="S11_manager_agent_buffered_reports",
        fn=scenario_s11_manager_agent_buffered_reports,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "manager"),
        description="工作流级管理 Agent 与双态缓冲汇报（真实 ZhuYeNativeHarness -> Fake LLM）",
    ),
    ScenarioSpec(
        name="S12_pricing_endpoint_ws_subflow",
        fn=scenario_s12_pricing_endpoint_ws_subflow,
        depends_on=("S2_auth_rbac_and_git_repo", "S3_zhuye_native_openai_multi_turn"),
        tags=("platform",),
        description="模型费率卡与成本报告、Deploy as API 命名端点、WebSocket 事件流、SubFlow + ArtifactPointer",
    ),
]
