#![deny(warnings)]
//! 数据转换与条件路由决定执行器（`executor = "transform"`）。

use std::collections::BTreeMap;

use async_trait::async_trait;
use flow_domain::redact_json_value;
use flow_protocol::{GateDecision, GateResult, NodeSpec};

use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext};

/// 确定性 JSON 字段重塑与条件路由标签发射器。
pub struct TransformExecutor;

#[async_trait]
impl NodeExecutor for TransformExecutor {
    fn kind(&self) -> &'static str {
        "transform"
    }

    async fn execute(
        &self,
        _node: &NodeSpec,
        ctx: NodeRunContext,
    ) -> Result<NodeOutput, NodeError> {
        let mut outputs = BTreeMap::new();

        if let Some(obj) = ctx
            .rendered_config
            .get("outputs")
            .and_then(|v| v.as_object())
        {
            for (k, v) in obj {
                outputs.insert(k.clone(), redact_json_value(v));
            }
        }

        if let Some(raw_json) = ctx
            .rendered_config
            .get("parse_json")
            .and_then(|v| v.as_str())
        {
            let parsed: serde_json::Value = serde_json::from_str(raw_json)
                .map_err(|e| NodeError::Execution(format!("transform parse_json 失败: {e}")))?;
            outputs.insert("parsed".to_string(), redact_json_value(&parsed));
        }

        let route = ctx
            .rendered_config
            .get("route")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();

        Ok(NodeOutput {
            outputs,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: "transform 数据转换完成".to_string(),
                route,
                ..Default::default()
            }),
            usage: Default::default(),
            capability_request: None,
            subflow_request: None,
        })
    }
}
