#![deny(warnings)]
//! 控制流内置执行器（如多分支汇聚 `join`）。

use std::collections::BTreeMap;

use async_trait::async_trait;
use flow_protocol::{GateDecision, GateResult, NodeSpec};

use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext};

/// 多分支汇聚（Join）节点执行器。
pub struct JoinExecutor;

#[async_trait]
impl NodeExecutor for JoinExecutor {
    fn kind(&self) -> &'static str {
        "join"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let mut outputs = BTreeMap::new();
        outputs.insert("joined_node".to_string(), serde_json::json!(node.id));
        outputs.insert(
            "available_vars".to_string(),
            serde_json::json!(ctx.workflow_vars.keys().collect::<Vec<_>>()),
        );

        Ok(NodeOutput {
            outputs,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: "分支汇聚完成".to_string(),
                action_required: None,
                summary: None,
                findings: vec![],
                route: vec![],
            }),
            usage: Default::default(),
        })
    }
}
