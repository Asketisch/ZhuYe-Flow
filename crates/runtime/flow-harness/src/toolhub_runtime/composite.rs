#![deny(warnings)]
//! ToolHub `composite` 运行时：多工具编排与严格模式 Jinja2 动态内容组装器。

use std::collections::BTreeMap;
use std::time::Instant;

use flow_domain::{MAX_COMPOSITE_TOOL_DEPTH, render_str_strict, render_value_strict};
use flow_protocol::CompositeToolStep;
use serde_json::{Map, Value, json};

use super::{ToolHubExecContext, ToolHubExecResult, execute_toolhub_spec};

/// 按步骤编排子工具并经严格模式 Jinja2 模板动态组装最终输出。
pub async fn execute_composite(
    tool_key: &str,
    steps: &[CompositeToolStep],
    output_template: &str,
    input: &Value,
    ctx: &ToolHubExecContext,
) -> ToolHubExecResult {
    let started = Instant::now();
    if ctx.depth >= MAX_COMPOSITE_TOOL_DEPTH {
        return ToolHubExecResult::err(
            format!(
                "Composite 工具 `{tool_key}` 嵌套深度超过上限（max={MAX_COMPOSITE_TOOL_DEPTH}），已阻断防止循环递归"
            ),
            0,
        );
    }

    const MAX_COMPOSITE_STEPS: usize = 20;
    const MAX_COMPOSITE_TOTAL_SECS: u64 = 300;
    if steps.len() > MAX_COMPOSITE_STEPS {
        return ToolHubExecResult::err(
            format!(
                "Composite 工具 `{tool_key}` 步骤数超限（{} > {MAX_COMPOSITE_STEPS}）",
                steps.len()
            ),
            0,
        );
    }

    let mut step_outputs = Map::new();
    let mut child_ctx = ctx.clone();
    child_ctx.depth = ctx.depth + 1;

    for step in steps {
        if ctx.cancel.is_cancelled() {
            return ToolHubExecResult::err(
                format!("Composite 工具 `{tool_key}` 执行被取消"),
                started.elapsed().as_millis() as u64,
            );
        }
        if started.elapsed().as_secs() >= MAX_COMPOSITE_TOTAL_SECS {
            return ToolHubExecResult::err(
                format!(
                    "Composite 工具 `{tool_key}` 总执行时长超过 {MAX_COMPOSITE_TOTAL_SECS}s 上限"
                ),
                started.elapsed().as_millis() as u64,
            );
        }
        let Some(target_spec) = ctx.available_tools.get(&step.tool_key) else {
            return ToolHubExecResult::err(
                format!(
                    "Composite 步骤 `{}` 引用的 ToolHub 工具 `{}` 不存在",
                    step.id, step.tool_key
                ),
                started.elapsed().as_millis() as u64,
            );
        };
        if let Some(pin_ver) = step.version.as_deref().filter(|s| !s.trim().is_empty())
            && target_spec.version != pin_ver
        {
            return ToolHubExecResult::err(
                format!(
                    "Composite 步骤 `{}` 锁定工具 `{}@{pin_ver}`，但快照版本为 `{}`",
                    step.id, step.tool_key, target_spec.version
                ),
                started.elapsed().as_millis() as u64,
            );
        }

        let scope = BTreeMap::from([
            ("input".to_string(), input.clone()),
            ("steps".to_string(), Value::Object(step_outputs.clone())),
        ]);
        let rendered_in = match render_value_strict(&step.input_template, &scope) {
            Ok(v) => v,
            Err(e) => {
                return ToolHubExecResult::err(
                    format!("Composite 步骤 `{}` 入参模板渲染失败: {e}", step.id),
                    started.elapsed().as_millis() as u64,
                );
            }
        };

        let res = execute_toolhub_spec(target_spec, rendered_in, &child_ctx).await;
        if !res.ok {
            return ToolHubExecResult::err(
                format!(
                    "Composite 步骤 `{}` 调用工具 `{}` 失败: {}",
                    step.id,
                    step.tool_key,
                    res.error.unwrap_or(res.output_text)
                ),
                started.elapsed().as_millis() as u64,
            );
        }
        let step_val = res
            .output_json
            .clone()
            .unwrap_or_else(|| json!({ "text": res.output_text }));
        step_outputs.insert(step.id.clone(), step_val);
    }

    let final_scope = BTreeMap::from([
        ("input".to_string(), input.clone()),
        ("steps".to_string(), Value::Object(step_outputs)),
    ]);
    let rendered = match render_str_strict(output_template, &final_scope) {
        Ok(s) => s,
        Err(e) => {
            return ToolHubExecResult::err(
                format!("Composite 动态内容组装模板渲染失败: {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
    };

    let parsed_json = serde_json::from_str::<Value>(rendered.trim()).ok();
    ToolHubExecResult {
        ok: true,
        output_text: rendered,
        output_json: parsed_json,
        stderr: None,
        duration_ms: started.elapsed().as_millis() as u64,
        error: None,
    }
}
