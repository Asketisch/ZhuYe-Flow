#![deny(warnings)]
//! 进程内注入给 `ZhuYe` 引擎的专用工作流工具。
//!
//! 包括结构化门禁上报工具 `submit_gate_result` 与只读上下文查询工具 `workflow_get_var`。

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use zhuye_protocol::{ContentBlock, PermissionMode, ToolError, ToolOutput};
use zhuye_tools::{Tool, ToolContext};

use flow_protocol::{GateDecision, GateFinding, GateResult, InputFieldSpec, ManagerDecision};

use crate::GateResultSink;

/// 将 `GateResult` 回传给工作流调度器的内置工具。
pub struct SubmitGateResultTool {
    sink: Arc<dyn GateResultSink>,
}

impl SubmitGateResultTool {
    /// 构造门禁上报工具。
    pub fn new(sink: Arc<dyn GateResultSink>) -> Self {
        Self { sink }
    }
}

#[async_trait]
impl Tool for SubmitGateResultTool {
    fn name(&self) -> &str {
        "submit_gate_result"
    }

    fn description(&self) -> &str {
        "提交当前工作流节点的最终结构化门禁裁决（decision: pass/rework/fail/human）、动态跳转目标（jump_to）、人工输入表单（input_schema）与条件路由标签（route）。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["decision", "reason"],
            "properties": {
                "decision": {
                    "type": "string",
                    "enum": ["pass", "rework", "fail", "human"]
                },
                "reason": { "type": "string" },
                "action_required": { "type": "string" },
                "summary": { "type": "string" },
                "jump_to": { "type": "string" },
                "findings": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["title"],
                        "properties": {
                            "severity": { "type": "string" },
                            "title": { "type": "string" },
                            "evidence": { "type": "string" }
                        }
                    }
                },
                "route": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "input_schema": {
                    "type": "array",
                    "items": { "type": "object" }
                }
            }
        })
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let decision_str = args
            .get("decision")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidArgs {
                message: "缺少必填字符串字段 decision".to_string(),
            })?;
        let decision = match decision_str {
            "pass" => GateDecision::Pass,
            "rework" => GateDecision::Rework,
            "fail" => GateDecision::Fail,
            "human" => GateDecision::Human,
            other => {
                return Err(ToolError::InvalidArgs {
                    message: format!("不支持的裁决类型 decision={other}"),
                });
            }
        };
        let reason = args
            .get("reason")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidArgs {
                message: "缺少必填字符串字段 reason".to_string(),
            })?
            .to_string();

        let action_required = args
            .get("action_required")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let summary = args
            .get("summary")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let jump_to = args
            .get("jump_to")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let findings: Vec<GateFinding> = args
            .get("findings")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| ToolError::InvalidArgs {
                message: format!("findings 解析失败: {e}"),
            })?
            .unwrap_or_default();
        let route: Vec<String> = args
            .get("route")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| ToolError::InvalidArgs {
                message: format!("route 解析失败: {e}"),
            })?
            .unwrap_or_default();
        let input_schema: Vec<InputFieldSpec> = args
            .get("input_schema")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| ToolError::InvalidArgs {
                message: format!("input_schema 解析失败: {e}"),
            })?
            .unwrap_or_default();

        let gate = GateResult {
            decision,
            reason,
            action_required,
            summary,
            jump_to,
            findings,
            route,
            input_schema,
        };
        self.sink
            .submit(gate.clone())
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?;

        let serialized = serde_json::to_string(&gate).unwrap_or_else(|_| "{}".to_string());
        Ok(ToolOutput {
            content: vec![ContentBlock::text(format!("已记录门禁裁决: {serialized}"))],
            is_error: false,
            metadata: json!({ "recorded": true }),
            elapsed_ms: 0,
        })
    }
}

/// 供 `ZhuYe` Agent 查询当前工作流只读上下文变量的内置工具。
pub struct WorkflowGetVarTool {
    vars: BTreeMap<String, Value>,
}

impl WorkflowGetVarTool {
    /// 使用只读变量映射构造工具实例。
    pub fn new(vars: BTreeMap<String, Value>) -> Self {
        Self { vars }
    }
}

#[async_trait]
impl Tool for WorkflowGetVarTool {
    fn name(&self) -> &str {
        "workflow_get_var"
    }

    fn description(&self) -> &str {
        "按名称读取当前工作流上下文中已脱敏的变量或上游节点输出；省略 key 时列出所有可用变量名。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "key": { "type": "string" }
            }
        })
    }

    fn is_concurrency_safe(&self) -> bool {
        true
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        if let Some(key) = args.get("key").and_then(|v| v.as_str()) {
            let val = self.vars.get(key).cloned().unwrap_or(Value::Null);
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| "null".to_string());
            return Ok(ToolOutput {
                content: vec![ContentBlock::text(text)],
                is_error: false,
                metadata: json!({ "key": key, "found": self.vars.contains_key(key) }),
                elapsed_ms: 0,
            });
        }
        let keys: Vec<&String> = self.vars.keys().collect();
        let text = serde_json::to_string_pretty(&keys).unwrap_or_else(|_| "[]".to_string());
        Ok(ToolOutput {
            content: vec![ContentBlock::text(text)],
            is_error: false,
            metadata: json!({ "keys_count": keys.len() }),
            elapsed_ms: 0,
        })
    }
}

/// 供工作流管理 Agent 提交结构化恢复或终态决策的内置工具。
pub struct SubmitManagerDecisionTool {
    decision_file: std::path::PathBuf,
}

impl SubmitManagerDecisionTool {
    /// 使用目标决策文件路径构造工具实例。
    pub fn new(decision_file: std::path::PathBuf) -> Self {
        Self { decision_file }
    }
}

#[async_trait]
impl Tool for SubmitManagerDecisionTool {
    fn name(&self) -> &str {
        "submit_manager_decision"
    }

    fn description(&self) -> &str {
        "提交工作流管理 Agent 的最终结构化决策（action: retry_node / jump_to / pass_node / ask_human / fail_run / complete / trigger_workflow / request_tool_forge）。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action", "reason"],
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["retry_node", "jump_to", "pass_node", "ask_human", "fail_run", "complete", "trigger_workflow", "request_tool_forge"]
                },
                "reason": { "type": "string" },
                "summary": { "type": "string" },
                "target_node_id": { "type": "string" },
                "guidance": { "type": "string" },
                "variables_patch": { "type": "object" },
                "route": { "type": "array", "items": { "type": "string" } },
                "workspace_policy": { "type": "string", "enum": ["keep", "rollback_git"] },
                "action_required": { "type": "string" },
                "input_schema": { "type": "array", "items": { "type": "object" } },
                "next_workflow_key": { "type": "string" },
                "next_workflow_inputs": { "type": "object" },
                "next_steps": { "type": "array", "items": { "type": "string" } },
                "capability_request": { "type": "object" }
            }
        })
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let decision: ManagerDecision =
            serde_json::from_value(args).map_err(|e| ToolError::InvalidArgs {
                message: format!("ManagerDecision 参数校验失败: {e}"),
            })?;
        let serialized = serde_json::to_string_pretty(&decision)
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        if let Some(parent) = self.decision_file.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ToolError::Execution(format!("创建决策目录失败: {e}")))?;
        }
        let tmp = self.decision_file.with_extension("json.tmp");
        tokio::fs::write(&tmp, serialized.as_bytes())
            .await
            .map_err(|e| ToolError::Execution(format!("写入临时决策文件失败: {e}")))?;
        tokio::fs::rename(&tmp, &self.decision_file)
            .await
            .map_err(|e| ToolError::Execution(format!("原子落盘决策文件失败: {e}")))?;
        Ok(ToolOutput {
            content: vec![ContentBlock::text(format!(
                "已记录管理决策: {}",
                decision.action.as_str()
            ))],
            is_error: false,
            metadata: json!({ "recorded": true, "action": decision.action.as_str() }),
            elapsed_ms: 0,
        })
    }
}
