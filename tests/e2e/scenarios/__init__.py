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
from .s13_llm_http_faults import scenario_s13_llm_http_faults
from .s14_llm_stream_protocol_faults import scenario_s14_llm_stream_protocol_faults
from .s15_llm_tool_semantic_faults import scenario_s15_llm_tool_semantic_faults
from .s16_llm_failover_and_retry import scenario_s16_llm_failover_and_retry
from .s17_manager_agent_faults import scenario_s17_manager_agent_faults
from .s18_executors_and_routing_matrix import scenario_s18_executors_and_routing_matrix
from .s19_timeouts_backoff_and_cancel import scenario_s19_timeouts_backoff_and_cancel
from .s20_chaos_worker_lease_concurrency import scenario_s20_chaos_worker_lease_concurrency
from .s21_external_cli_and_mcp_faults import scenario_s21_external_cli_and_mcp_faults
from .s22_platform_domain_exhaustion import scenario_s22_platform_domain_exhaustion
from .s23_security_boundaries_and_negative import scenario_s23_security_boundaries_and_negative
from .s24_docker_sandbox_and_egress import scenario_s24_docker_sandbox_and_egress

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
    ScenarioSpec(
        name="S13_llm_http_faults",
        fn=scenario_s13_llm_http_faults,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("llm", "llm-faults", "resilience"),
        description="4 协议 Pairwise 瞬态 HTTP 恢复与不可重试故障/配额耗尽/脱敏全矩阵",
    ),
    ScenarioSpec(
        name="S14_llm_stream_protocol_faults",
        fn=scenario_s14_llm_stream_protocol_faults,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("llm", "llm-faults", "resilience"),
        description="多协议传输断流、流内错误帧重置、畸变载荷、静默看门狗与取消断连",
    ),
    ScenarioSpec(
        name="S15_llm_tool_semantic_faults",
        fn=scenario_s15_llm_tool_semantic_faults,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("llm", "llm-faults", "resilience"),
        description="畸形工具 JSON/缺失必填/未知工具/重复 ID 自愈、SSTI 防护与并行混合工具",
    ),
    ScenarioSpec(
        name="S16_llm_failover_and_retry",
        fn=scenario_s16_llm_failover_and_retry,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("llm", "llm-faults", "resilience"),
        description="多凭据池冷却 Failover（验证不被环境变量单条目覆写）与 Responses API 流内故障恢复",
    ),
    ScenarioSpec(
        name="S17_manager_agent_faults",
        fn=scenario_s17_manager_agent_faults,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("manager", "llm-faults", "resilience"),
        description="管理 Agent 全动作矩阵、非法 jump_to 拦截、自身 LLM 故障兜底与取消保护",
    ),
    ScenarioSpec(
        name="S18_executors_and_routing_matrix",
        fn=scenario_s18_executors_and_routing_matrix,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("core", "resilience"),
        description="全量 Task 执行器（http/git/artifact/transform/toolhub_*）、Default 边与 Join/错误策略",
    ),
    ScenarioSpec(
        name="S19_timeouts_backoff_and_cancel",
        fn=scenario_s19_timeouts_backoff_and_cancel,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("resilience",),
        description="指数退避重试、自定义不可重试错误、退避期取消、硬超时与自纠错转人工",
    ),
    ScenarioSpec(
        name="S20_chaos_worker_lease_concurrency",
        fn=scenario_s20_chaos_worker_lease_concurrency,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("chaos", "resilience"),
        description="多 Worker 并发认领、审批乐观锁冲突与 SIGKILL 租约过期接管混沌测试",
    ),
    ScenarioSpec(
        name="S21_external_cli_and_mcp_faults",
        fn=scenario_s21_external_cli_and_mcp_faults,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("extcli", "resilience", "security"),
        description="外部 CLI 上游 500 传播、宿主机密钥环境清洗与超时中止",
    ),
    ScenarioSpec(
        name="S22_platform_domain_exhaustion",
        fn=scenario_s22_platform_domain_exhaustion,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("platform",),
        description="Executor Configs/模型清单故障、Fork/Steer、PM Roadmap/Triage、ToolHub、Evidence 与全部内置 SOP 校验",
    ),
    ScenarioSpec(
        name="S23_security_boundaries_and_negative",
        fn=scenario_s23_security_boundaries_and_negative,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("security", "resilience"),
        description="非法 TOML/环/悬空边、严格模板未定义变量、路径穿越、伪造 JWT/PAT 与全出口脱敏扫描",
    ),
    ScenarioSpec(
        name="S24_docker_sandbox_and_egress",
        fn=scenario_s24_docker_sandbox_and_egress,
        depends_on=("S2_auth_rbac_and_git_repo",),
        tags=("docker",),
        description="可选真实 Docker 沙箱与镜像缺失负向校验（仅 --tag docker）",
    ),
]
