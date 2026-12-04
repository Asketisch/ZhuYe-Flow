//! 工作流 TOML 编解码与继承解析入口。
//!
//! 支撑 Web 画布与 TOML 配置的双向无损转换、`extends` 增量派生解析以及 CLI `zhuye-flow validate`。

use flow_protocol::{WorkflowIr, WorkflowTomlDocument};
use thiserror::Error;

use crate::inheritance::{InheritanceError, resolve_inheritance_chain};
use crate::{GraphValidationError, validate_workflow_ir};

/// TOML 编解码与校验错误。
#[derive(Debug, Error)]
pub enum WorkflowCodecError {
    #[error("TOML 解析失败: {0}")]
    TomlDeserialize(#[from] toml::de::Error),
    #[error("TOML 序列化失败: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("工作流图校验失败: {0}")]
    Validation(#[from] GraphValidationError),
    #[error("工作流继承解析失败: {0}")]
    Inheritance(#[from] InheritanceError),
}

/// 解析 TOML 文档（可为完整 IR 或 `extends` 增量定义）。
pub fn parse_toml_document(src: &str) -> Result<WorkflowTomlDocument, WorkflowCodecError> {
    Ok(toml::from_str(src)?)
}

/// 从 TOML 文本解析独立 [`WorkflowIr`] 并校验拓扑约束。
pub fn parse_and_validate_toml(src: &str) -> Result<WorkflowIr, WorkflowCodecError> {
    let doc = parse_toml_document(src)?;
    match doc {
        WorkflowTomlDocument::Full(ir) => {
            validate_workflow_ir(&ir)?;
            Ok(ir)
        }
        WorkflowTomlDocument::Delta(d) => Err(WorkflowCodecError::Inheritance(
            InheritanceError::ParentNotFound(d.extends),
        )),
    }
}

/// 解析含可选 `extends` 继承链的 TOML 文档并执行拓扑校验。
pub fn resolve_and_validate_toml<F>(
    src: &str,
    loader: &mut F,
) -> Result<WorkflowIr, WorkflowCodecError>
where
    F: FnMut(&str) -> Result<Option<WorkflowTomlDocument>, String>,
{
    let doc = parse_toml_document(src)?;
    let ir = match doc {
        WorkflowTomlDocument::Full(ir) => ir,
        WorkflowTomlDocument::Delta(delta) => {
            resolve_inheritance_chain(&delta.key, &delta, loader)?
        }
    };
    validate_workflow_ir(&ir)?;
    Ok(ir)
}

/// 将 [`WorkflowIr`] 序列化为可读性良好的 TOML 文本。
pub fn to_toml_pretty(ir: &WorkflowIr) -> Result<String, WorkflowCodecError> {
    Ok(toml::to_string_pretty(ir)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_demo_toml_roundtrip_and_validates() {
        let src = include_str!("../../../../templates/sops/generic-sandbox-demo.toml");
        let ir = parse_and_validate_toml(src).expect("示例 SOP TOML 应通过校验");
        assert_eq!(ir.key, "generic-sandbox-demo");
        assert_eq!(ir.nodes.len(), 3);
        assert_eq!(ir.finally_nodes.len(), 1);
        let serialized = to_toml_pretty(&ir).expect("序列化为 TOML 不应失败");
        let reparsed = parse_and_validate_toml(&serialized).expect("往返解析应通过校验");
        assert_eq!(ir.key, reparsed.key);
        assert_eq!(ir.nodes.len(), reparsed.nodes.len());
    }
}
