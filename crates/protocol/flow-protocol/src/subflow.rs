//! 通用子工作流调用策略、失败处理、沙箱继承与动态调用载荷契约。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_max_subflow_invocations() -> u32 {
    8
}

fn default_max_subflow_depth() -> u8 {
    8
}

/// 子工作流执行模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubFlowExecutionMode {
    /// 挂起父 Run 并释放 Worker 租约，待子 Run 终态后原子唤醒父 Run（默认）。
    #[default]
    SuspendAndResume,
    /// 在当前 Worker 协程内同步内联执行（兼容旧版轻量同步子流）。
    Inline,
}

/// 子工作流失败或取消时父节点的处理策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubFlowFailurePolicy {
    /// 直接令父节点与父 Run 进入失败分支（默认）。
    #[default]
    Fail,
    /// 平滑降级为人工审批介入，防止父 Run 永久挂起。
    FallbackApproval,
    /// 将子流错误写入节点输出并继续推进父工作流。
    ContinueWithError,
}

impl SubFlowFailurePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fail => "fail",
            Self::FallbackApproval => "fallback_approval",
            Self::ContinueWithError => "continue_with_error",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fail" => Some(Self::Fail),
            "fallback_approval" => Some(Self::FallbackApproval),
            "continue_with_error" => Some(Self::ContinueWithError),
            _ => None,
        }
    }
}

/// 子工作流沙箱继承策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubFlowSandboxPolicy {
    /// 使用子工作流独立隔离沙箱（默认）。
    #[default]
    Isolate,
    /// 共享父工作流沙箱上下文标识。
    ShareParent,
    /// 从父工作流工作区/快照作为种子派生子工作区。
    SeedFromParent,
}

impl SubFlowSandboxPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Isolate => "isolate",
            Self::ShareParent => "share_parent",
            Self::SeedFromParent => "seed_from_parent",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "isolate" => Some(Self::Isolate),
            "share_parent" => Some(Self::ShareParent),
            "seed_from_parent" => Some(Self::SeedFromParent),
            _ => None,
        }
    }
}

/// Agent 动态调用子工作流的授权与预算策略。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubflowInvocationPolicy {
    /// 是否允许 Agent 在执行期通过 `invoke_subworkflow` 发起子工作流。
    #[serde(default)]
    pub enabled: bool,
    /// 允许调用的子工作流 key 白名单（为空表示仅在显式开启时允许任意可见工作流）。
    #[serde(default)]
    pub allowed_subflows: Vec<String>,
    /// 单次父 Run 允许触发的子工作流调用总次数上限。
    #[serde(default = "default_max_subflow_invocations")]
    pub max_invocations_per_run: u32,
    /// 未显式指定时是否默认挂起父流等待子流结束后唤醒。
    #[serde(default = "default_true")]
    pub default_wait_and_resume: bool,
    /// 最大允许嵌套深度。
    #[serde(default = "default_max_subflow_depth")]
    pub max_depth: u8,
}

impl Default for SubflowInvocationPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            allowed_subflows: Vec::new(),
            max_invocations_per_run: default_max_subflow_invocations(),
            default_wait_and_resume: true,
            max_depth: default_max_subflow_depth(),
        }
    }
}

/// Agent 节点或管理 Agent 在运行期动态提交的子工作流调用载荷。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicSubflowPayload {
    /// 目标子工作流 key。
    pub workflow_ref: String,
    /// 可选：锁定目标修订号。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_pin: Option<i32>,
    /// 传给子工作流的输入参数对象。
    #[serde(default)]
    pub inputs: BTreeMap<String, serde_json::Value>,
    /// 是否挂起父工作流等待子工作流完成后唤醒续跑。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_and_resume: Option<bool>,
    /// 子工作流失败或取消时的处理策略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_failure: Option<SubFlowFailurePolicy>,
    /// 子工作流沙箱继承策略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<SubFlowSandboxPolicy>,
    /// 子工作流终态变量回填至父 Run 变量的映射（`父变量名 -> 子变量路径/模板`）。
    #[serde(default)]
    pub output_mapping: BTreeMap<String, String>,
    /// 可选：触发本次子工作流的原因说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
