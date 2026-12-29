//! 多子代理讨论（Council / Discussion）节点与结论契约。

use serde::{Deserialize, Serialize};

use crate::toolhub::ToolRuntimeKind;

fn default_max_rounds() -> u32 {
    3
}

fn default_consensus_window() -> u32 {
    1
}

/// 讨论编排模式（对应上游 `zhuye_discussion::DiscussionMode`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscussionModeSpec {
    /// 并发发言，每轮收齐响应后进入下一轮（默认）。
    #[default]
    Concurrent,
    /// 按列表顺序串行发言。
    Sequential,
}

/// 参与讨论的子代理配置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscussionParticipantSpec {
    /// 讨论角色标识（须满足子代理规范：小写字母、数字、下划线或连字符）。
    pub role: String,
    /// 可选：引用冻结快照中的团队角色 key（继承 prompt / skills / tools）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_ref: Option<String>,
    /// 参与者补充系统提示词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// 可选：独立模型覆写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 可选：单轮最大工具回合数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    /// 可选：参与者可见工具白名单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_tools: Vec<String>,
    /// 可选：参与者可见 Skill 白名单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_skills: Vec<String>,
}

/// 主代理（Lead）综合定论配置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscussionLeadSpec {
    /// 可选：引用冻结快照中的角色 key。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_ref: Option<String>,
    /// 主代理汇总指令覆盖。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// 可选：独立模型覆写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// 多子代理评议结论动作。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CouncilDecisionKind {
    /// 确需新建项目专属工具，进入规划/开发/测试/发布流程。
    #[default]
    Build,
    /// 既有工具存在缺陷或能力不足，进入 SemVer 自迭代流程。
    Iterate,
    /// ToolHub 已有现成工具可满足需求，直接复用挂载。
    ReuseExisting,
    /// 一次性临时需求或存在安全风险，驳回造工具请求。
    Reject,
}

impl CouncilDecisionKind {
    /// 返回稳定路由标签字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Iterate => "iterate",
            Self::ReuseExisting => "reuse_existing",
            Self::Reject => "reject",
        }
    }

    /// 解析路由标签字符串。
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "build" => Some(Self::Build),
            "iterate" => Some(Self::Iterate),
            "reuse_existing" => Some(Self::ReuseExisting),
            "reject" => Some(Self::Reject),
            _ => None,
        }
    }
}

/// 主代理对多子代理讨论汇总后的结构化评议结论。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CouncilVerdict {
    /// 最终裁决动作（兼作路由标签）。
    pub decision: CouncilDecisionKind,
    /// 推荐新建、迭代或复用的工具 key。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_tool_key: Option<String>,
    /// 若为 `iterate` 或 `reuse_existing`，目标基线工具版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    /// 推荐的工具运行时形态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_runtime: Option<ToolRuntimeKind>,
    /// 风险等级评估（`low` / `medium` / `high`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_risk: Option<String>,
    /// 汇总结论摘要。
    #[serde(default)]
    pub summary: String,
    /// 分歧或保留意见清单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dissenting_points: Vec<String>,
    /// 决策依据说明。
    #[serde(default)]
    pub rationale: String,
    /// 讨论实际进行的轮数。
    #[serde(default)]
    pub rounds_completed: u32,
    /// 讨论是否达成共识。
    #[serde(default)]
    pub consensus_reached: bool,
}

/// 工具扩展工单动作类型：新建或对现有工具进行 SemVer 自迭代。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityRequestAction {
    /// 创建新工具（默认）。
    #[default]
    Create,
    /// 基于现有已发布工具进行版本迭代与回归验证。
    Iterate,
}

impl CapabilityRequestAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Iterate => "iterate",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "create" => Some(Self::Create),
            "iterate" => Some(Self::Iterate),
            _ => None,
        }
    }
}

/// `NodeKind::Discussion` 默认轮数辅助函数。
pub fn default_discussion_max_rounds() -> u32 {
    default_max_rounds()
}

/// `NodeKind::Discussion` 默认共识窗口辅助函数。
pub fn default_discussion_consensus_window() -> u32 {
    default_consensus_window()
}
