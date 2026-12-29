#![deny(warnings)]
//! 注入给 `ZhuYe` 原生引擎的通用子工作流调用宿主工具（`invoke_subworkflow`）。
//!
//! 允许 Agent 在遇到可委托或需先置执行的独立流程时，按节点/工作流策略动态拉起任意子工作流；
//! 当 `wait_and_resume = true` 时同时返回 `metadata["stop_turn"] = true`，触发上游 `ZhuYe`
//! 引擎立即收口本回合，交由 `flow-engine` 挂起父 Run 并释放 Worker 租约。

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use flow_protocol::{DynamicSubflowPayload, SubFlowFailurePolicy, SubFlowSandboxPolicy};
use serde_json::{Value, json};
use zhuye_protocol::{ContentBlock, PermissionMode, ToolError, ToolOutput};
use zhuye_tools::{Tool, ToolContext};

use crate::SubflowRequestSink;

/// 动态发起子工作流调用的宿主工具。
pub struct InvokeSubworkflowTool {
    sink: Arc<dyn SubflowRequestSink>,
    allowed_subflows: Vec<String>,
}

impl InvokeSubworkflowTool {
    /// 创建绑定上报通道与可选白名单提示的 `invoke_subworkflow` 工具。
    pub fn new(sink: Arc<dyn SubflowRequestSink>, allowed_subflows: Vec<String>) -> Self {
        Self {
            sink,
            allowed_subflows,
        }
    }
}

#[async_trait]
impl Tool for InvokeSubworkflowTool {
    fn name(&self) -> &str {
        "invoke_subworkflow"
    }

    fn description(&self) -> &str {
        "调用另一个已注册工作流作为子工作流。当 wait_and_resume=true（默认）时，当前工作流会立即暂停并释放资源，待子工作流完成后自动唤醒续跑并将结果回填至上下文。"
    }

    fn parameters_schema(&self) -> Value {
        let mut wf_prop = json!({
            "type": "string",
            "description": "目标子工作流 key"
        });
        if !self.allowed_subflows.is_empty()
            && let Some(obj) = wf_prop.as_object_mut()
        {
            obj.insert("enum".to_string(), json!(self.allowed_subflows));
        }
        json!({
            "type": "object",
            "required": ["workflow_ref"],
            "properties": {
                "workflow_ref": wf_prop,
                "version_pin": { "type": "integer", "description": "可选：锁定子工作流修订版本号" },
                "inputs": { "type": "object", "description": "传递给子工作流的输入变量对象" },
                "wait_and_resume": { "type": "boolean", "description": "是否暂停父流等待子流完成后自动唤醒续跑（默认 true）" },
                "on_failure": { "type": "string", "enum": ["fail", "fallback_approval", "continue_with_error"] },
                "sandbox_policy": { "type": "string", "enum": ["isolate", "share_parent", "seed_from_parent"] },
                "output_mapping": { "type": "object", "description": "子工作流终态变量回填映射（父变量名 -> 子变量名或模板）" },
                "reason": { "type": "string", "description": "调用子工作流的原因说明" }
            }
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let workflow_ref = args
            .get("workflow_ref")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ToolError::InvalidArgs {
                message: "缺少必填字段 workflow_ref".to_string(),
            })?
            .to_string();
        let version_pin = args
            .get("version_pin")
            .and_then(Value::as_i64)
            .and_then(|v| i32::try_from(v).ok());
        let inputs: BTreeMap<String, Value> = args
            .get("inputs")
            .and_then(Value::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        let wait_and_resume = args.get("wait_and_resume").and_then(Value::as_bool);
        let on_failure = args
            .get("on_failure")
            .and_then(Value::as_str)
            .and_then(SubFlowFailurePolicy::parse);
        let sandbox_policy = args
            .get("sandbox_policy")
            .and_then(Value::as_str)
            .and_then(SubFlowSandboxPolicy::parse);
        let output_mapping: BTreeMap<String, String> = args
            .get("output_mapping")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let reason = args
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let payload = DynamicSubflowPayload {
            workflow_ref,
            version_pin,
            inputs,
            wait_and_resume,
            on_failure,
            sandbox_policy,
            output_mapping,
            reason,
        };
        self.sink
            .submit(payload.clone())
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?;

        let stop_turn = wait_and_resume.unwrap_or(true);
        let serialized = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
        Ok(ToolOutput {
            content: vec![ContentBlock::text(format!(
                "已登记子工作流调用请求，引擎将按策略执行并协调挂起/唤醒: {serialized}"
            ))],
            is_error: false,
            metadata: json!({
                "recorded": true,
                "stop_turn": stop_turn,
            }),
            elapsed_ms: 0,
        })
    }
}

/// 若当前节点允许动态子工作流调用且提供上报通道，则注册 `invoke_subworkflow` 工具。
pub fn register_subflow_tool_for_native(
    inv: &crate::HarnessInvocation,
    tools_reg: &zhuye_tools::ToolRegistry,
) {
    if inv.allow_dynamic_subflow
        && let Some(sink) = &inv.subflow_sink
    {
        tools_reg.register_with_source(
            zhuye_tools::ToolSource::Runtime,
            Arc::new(InvokeSubworkflowTool::new(
                sink.clone(),
                inv.allowed_subflows.clone(),
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemorySubflowRequestSink;

    #[tokio::test]
    async fn invoke_subworkflow_records_payload_and_sets_stop_turn_on_wait() {
        let sink = Arc::new(MemorySubflowRequestSink::new());
        let tool = InvokeSubworkflowTool::new(sink.clone(), vec!["child-wf".to_string()]);
        let ctx = ToolContext::default();
        let out = tool
            .execute(
                ctx.clone(),
                json!({
                    "workflow_ref": "child-wf",
                    "inputs": { "target": "demo" },
                    "wait_and_resume": true,
                    "on_failure": "fallback_approval"
                }),
            )
            .await
            .unwrap();
        assert_eq!(out.metadata["stop_turn"], json!(true));
        let rec = sink.take().unwrap();
        assert_eq!(rec.workflow_ref, "child-wf");
        assert_eq!(rec.on_failure, Some(SubFlowFailurePolicy::FallbackApproval));

        let out_async = tool
            .execute(
                ctx,
                json!({
                    "workflow_ref": "child-wf",
                    "wait_and_resume": false
                }),
            )
            .await
            .unwrap();
        assert_eq!(out_async.metadata["stop_turn"], json!(false));
    }
}
