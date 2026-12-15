//! 结构化人工输入表单校验与变量提升规范化。

use std::collections::BTreeMap;

use flow_protocol::{InputFieldSpec, InputFieldType};
use serde_json::Value;

/// 校验并规范化后的结构化人工输入结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ValidatedInputs {
    /// 写入当前节点 `human_input` 及节点 `outputs.human_input` 的标准化字段集合。
    pub values: BTreeMap<String, Value>,
    /// 标记了 `promote_to_var = true` 的字段集合（同步写入 Run 全局 `variables`）。
    pub promoted: BTreeMap<String, Value>,
}

fn is_empty_value(val: &Value) -> bool {
    match val {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn normalize_field_value(spec: &InputFieldSpec, raw: Value) -> Result<Value, String> {
    match spec.field_type {
        InputFieldType::Text | InputFieldType::Textarea | InputFieldType::Secret => match raw {
            Value::String(s) => Ok(Value::String(s)),
            other => Ok(Value::String(other.to_string())),
        },
        InputFieldType::Number => match raw {
            Value::Number(_) => Ok(raw),
            Value::String(s) => {
                let trimmed = s.trim();
                if let Ok(i) = trimmed.parse::<i64>() {
                    Ok(Value::Number(i.into()))
                } else if let Ok(f) = trimmed.parse::<f64>()
                    && let Some(num) = serde_json::Number::from_f64(f)
                {
                    Ok(Value::Number(num))
                } else {
                    Err(format!("字段 `{}` 需要数字类型", spec.name))
                }
            }
            _ => Err(format!("字段 `{}` 需要数字类型", spec.name)),
        },
        InputFieldType::Boolean => match raw {
            Value::Bool(_) => Ok(raw),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => Ok(Value::Bool(true)),
                "false" | "0" | "no" | "off" => Ok(Value::Bool(false)),
                _ => Err(format!("字段 `{}` 需要布尔值", spec.name)),
            },
            _ => Err(format!("字段 `{}` 需要布尔值", spec.name)),
        },
        InputFieldType::Select => {
            let s = match raw {
                Value::String(v) => v,
                other => other.to_string(),
            };
            if !spec.options.is_empty() && !spec.options.contains(&s) {
                return Err(format!(
                    "字段 `{}` 取值 `{s}` 不在可选项 {:?} 内",
                    spec.name, spec.options
                ));
            }
            Ok(Value::String(s))
        }
        InputFieldType::MultiSelect => {
            let arr = match raw {
                Value::Array(items) => items
                    .into_iter()
                    .map(|v| match v {
                        Value::String(s) => s,
                        other => other.to_string(),
                    })
                    .collect::<Vec<_>>(),
                Value::String(s) => s
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToString::to_string)
                    .collect(),
                _ => return Err(format!("字段 `{}` 需要字符串数组", spec.name)),
            };
            if !spec.options.is_empty() {
                for item in &arr {
                    if !spec.options.contains(item) {
                        return Err(format!(
                            "字段 `{}` 取值 `{item}` 不在可选项 {:?} 内",
                            spec.name, spec.options
                        ));
                    }
                }
            }
            Ok(Value::Array(arr.into_iter().map(Value::String).collect()))
        }
        InputFieldType::Json => match raw {
            Value::String(s) => serde_json::from_str(&s)
                .map_err(|e| format!("字段 `{}` 的 JSON 格式无效: {e}", spec.name)),
            other => Ok(other),
        },
    }
}

/// 根据 `schema` 校验并填充 `raw_values`（支持默认值补齐、类型强校验与变量提升）。
pub fn validate_and_normalize_inputs(
    schema: &[InputFieldSpec],
    raw_values: &BTreeMap<String, Value>,
) -> Result<ValidatedInputs, String> {
    let mut out = ValidatedInputs::default();

    for spec in schema {
        let candidate = raw_values
            .get(&spec.name)
            .cloned()
            .filter(|v| !is_empty_value(v))
            .or_else(|| spec.default.clone());

        let Some(raw) = candidate else {
            if spec.required {
                let label = if spec.label.trim().is_empty() {
                    spec.name.as_str()
                } else {
                    spec.label.as_str()
                };
                return Err(format!("缺少必填输入项 `{label}` ({})", spec.name));
            }
            continue;
        };

        if spec.required && is_empty_value(&raw) {
            let label = if spec.label.trim().is_empty() {
                spec.name.as_str()
            } else {
                spec.label.as_str()
            };
            return Err(format!("必填输入项 `{label}` ({}) 不能为空", spec.name));
        }

        let normalized = normalize_field_value(spec, raw)?;
        if spec.promote_to_var {
            out.promoted.insert(spec.name.clone(), normalized.clone());
        }
        out.values.insert(spec.name.clone(), normalized);
    }

    // 透传未在 schema 显式声明的附加键值，便于临时补充自由参数
    for (k, v) in raw_values {
        if !out.values.contains_key(k) {
            out.values.insert(k.clone(), v.clone());
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_required_defaults_select_and_promotes() {
        let schema = vec![
            InputFieldSpec {
                name: "env".into(),
                label: "目标环境".into(),
                field_type: InputFieldType::Select,
                required: true,
                options: vec!["staging".into(), "prod".into()],
                promote_to_var: true,
                ..Default::default()
            },
            InputFieldSpec {
                name: "dry_run".into(),
                label: "演练模式".into(),
                field_type: InputFieldType::Boolean,
                default: Some(Value::Bool(true)),
                ..Default::default()
            },
        ];

        let missing = BTreeMap::new();
        assert!(validate_and_normalize_inputs(&schema, &missing).is_err());

        let invalid_opt = BTreeMap::from([("env".into(), Value::String("dev".into()))]);
        assert!(validate_and_normalize_inputs(&schema, &invalid_opt).is_err());

        let ok_raw = BTreeMap::from([("env".into(), Value::String("staging".into()))]);
        let res = validate_and_normalize_inputs(&schema, &ok_raw).unwrap();
        assert_eq!(
            res.values.get("env"),
            Some(&Value::String("staging".into()))
        );
        assert_eq!(res.values.get("dry_run"), Some(&Value::Bool(true)));
        assert_eq!(
            res.promoted.get("env"),
            Some(&Value::String("staging".into()))
        );
        assert!(!res.promoted.contains_key("dry_run"));
    }
}
