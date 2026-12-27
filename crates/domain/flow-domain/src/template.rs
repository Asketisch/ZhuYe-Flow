//! 严格模式模板渲染器。
//!
//! 启用 `UndefinedBehavior::Strict`，模板中引用未定义变量时立即失败并定位变量名，
//! 同时提供 `config`（节点局部可见）与 `inject_variables`（全局提升）的双层作用域解析。

use std::collections::BTreeMap;

use minijinja::{Environment, UndefinedBehavior};
use thiserror::Error;

/// 模板渲染错误。
#[derive(Debug, Error)]
pub enum TemplateError {
    #[error("模板语法或渲染失败: {0}")]
    Render(#[from] minijinja::Error),
}

/// 单次模板渲染允许消耗的最大指令燃料，防止恶意循环模板导致 Worker 线程卡死。
const TEMPLATE_FUEL_LIMIT: u64 = 10_000;

/// 严格模式渲染单个字符串模板。
pub fn render_str_strict(
    template_src: &str,
    vars: &BTreeMap<String, serde_json::Value>,
) -> Result<String, TemplateError> {
    if !template_src.contains("{{") && !template_src.contains("{%") && !template_src.contains("{#")
    {
        return Ok(template_src.to_string());
    }
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_fuel(Some(TEMPLATE_FUEL_LIMIT));
    let tmpl = env.template_from_str(template_src)?;
    let rendered = tmpl.render(vars)?;
    Ok(rendered)
}

/// 递归严格渲染任意 JSON 值内的模板字符串。
pub fn render_value_strict(
    value: &serde_json::Value,
    vars: &BTreeMap<String, serde_json::Value>,
) -> Result<serde_json::Value, TemplateError> {
    match value {
        serde_json::Value::String(s) => Ok(serde_json::Value::String(render_str_strict(s, vars)?)),
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(render_value_strict(item, vars)?);
            }
            Ok(serde_json::Value::Array(out))
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), render_value_strict(v, vars)?);
            }
            Ok(serde_json::Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

/// 严格评估节点 `skip_condition`（支持 Jinja 模板与裸布尔表达式；未定义变量立即报错）。
pub fn eval_skip_condition_strict(
    expr: Option<&str>,
    vars: &BTreeMap<String, serde_json::Value>,
) -> Result<bool, TemplateError> {
    let Some(raw) = expr.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let rendered = if raw.contains("{{") || raw.contains("{%") {
        render_str_strict(raw, vars)?
    } else if raw.contains("%}") || raw.contains("{#") || raw.contains("#}") {
        // 防止裸表达式注入模板闭合标签逃逸 {% if ... %}。
        return Err(TemplateError::Render(minijinja::Error::new(
            minijinja::ErrorKind::SyntaxError,
            "skip_condition 裸表达式禁止包含模板标签定界符",
        )));
    } else {
        // 裸表达式（如 `skip_tests == true`）须经严格 minijinja 条件求值，防止直接作为非空字面量恒为真。
        let wrapped = format!("{{% if {raw} %}}true{{% else %}}false{{% endif %}}");
        render_str_strict(&wrapped, vars)?
    };
    let normalized = rendered.trim().to_ascii_lowercase();
    Ok(!matches!(
        normalized.as_str(),
        "" | "0" | "false" | "none" | "null" | "[]"
    ))
}

/// 节点局部作用域与变量提升渲染结果。
pub struct RenderedNodeScope {
    /// 仅本节点可见的已渲染配置。
    pub node_config: BTreeMap<String, serde_json::Value>,
    /// 显式提升写入全局 `variables` 的变量。
    pub promoted_variables: BTreeMap<String, serde_json::Value>,
    /// 合并后的提示词渲染上下文（`global_vars` + `node_config`）。
    pub prompt_scope: BTreeMap<String, serde_json::Value>,
}

/// 按严格作用域规则依次渲染节点的 `config` 与 `inject_variables`。
pub fn resolve_node_scope(
    global_vars: &BTreeMap<String, serde_json::Value>,
    config: &BTreeMap<String, serde_json::Value>,
    inject_variables: &BTreeMap<String, serde_json::Value>,
) -> Result<RenderedNodeScope, TemplateError> {
    let mut local_scope = global_vars.clone();
    let mut node_config = BTreeMap::new();
    for (k, v) in config {
        let rendered = render_value_strict(v, &local_scope)?;
        local_scope.insert(k.clone(), rendered.clone());
        node_config.insert(k.clone(), rendered);
    }

    let mut promoted_variables = BTreeMap::new();
    for (k, v) in inject_variables {
        let rendered = render_value_strict(v, &local_scope)?;
        local_scope.insert(k.clone(), rendered.clone());
        promoted_variables.insert(k.clone(), rendered);
    }

    Ok(RenderedNodeScope {
        node_config,
        promoted_variables,
        prompt_scope: local_scope,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_mode_rejects_missing_variable() {
        let vars = BTreeMap::new();
        let err = render_str_strict("echo {{ missing_var }}", &vars).unwrap_err();
        assert!(!err.to_string().is_empty());
    }

    #[test]
    fn strict_mode_renders_defined_variable() {
        let mut vars = BTreeMap::new();
        vars.insert("branch".to_string(), serde_json::json!("develop"));
        let out = render_str_strict("git checkout {{ branch }}", &vars).unwrap();
        assert_eq!(out, "git checkout develop");
    }

    #[test]
    fn node_scope_isolates_config_and_promotes_inject_variables() {
        let mut globals = BTreeMap::new();
        globals.insert("feature".to_string(), serde_json::json!("auth"));
        let mut cfg = BTreeMap::new();
        cfg.insert(
            "report_path".to_string(),
            serde_json::json!("reports/{{ feature }}.md"),
        );
        let mut inject = BTreeMap::new();
        inject.insert(
            "shared_report".to_string(),
            serde_json::json!("{{ report_path }}"),
        );

        let scope = resolve_node_scope(&globals, &cfg, &inject).unwrap();
        assert_eq!(
            scope.node_config.get("report_path"),
            Some(&serde_json::json!("reports/auth.md"))
        );
        assert_eq!(
            scope.promoted_variables.get("shared_report"),
            Some(&serde_json::json!("reports/auth.md"))
        );
    }

    #[test]
    fn bare_skip_condition_evaluates_strictly_without_truthy_literal_bug() {
        let mut vars = BTreeMap::new();
        vars.insert("skip_tests".to_string(), serde_json::json!(false));
        assert!(!eval_skip_condition_strict(Some("skip_tests == true"), &vars).unwrap());
        vars.insert("skip_tests".to_string(), serde_json::json!(true));
        assert!(eval_skip_condition_strict(Some("skip_tests == true"), &vars).unwrap());
        // 未定义变量必须严格报错而非静默透传
        assert!(eval_skip_condition_strict(Some("unknown_flag == true"), &vars).is_err());
    }
}
