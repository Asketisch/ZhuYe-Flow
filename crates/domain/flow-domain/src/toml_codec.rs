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
///
/// 按顶层表结构显式判别：若含 `extends` 且未声明非空 `[[nodes]]` 则按增量 `Delta` 解析，
/// 避免带 `extends` 溯源标记的完整 IR 被 untagged 枚举静默丢弃 `[[nodes]]`。
pub fn parse_toml_document(src: &str) -> Result<WorkflowTomlDocument, WorkflowCodecError> {
    let val: toml::Value = toml::from_str(src)?;
    if let Some(table) = val.as_table() {
        let has_extends = table
            .get("extends")
            .and_then(toml::Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        let has_full_nodes = table
            .get("nodes")
            .and_then(toml::Value::as_array)
            .is_some_and(|arr| !arr.is_empty());
        if has_extends && !has_full_nodes {
            let delta: flow_protocol::WorkflowDeltaSpec = toml::from_str(src)?;
            return Ok(WorkflowTomlDocument::Delta(delta));
        }
        let full: WorkflowIr = toml::from_str(src)?;
        return Ok(WorkflowTomlDocument::Full(full));
    }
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

    #[test]
    fn full_ir_with_extends_and_nodes_preserves_nodes() {
        let src = r#"
schema_version = "v1"
key = "derived-full"
name = "Derived Full"
extends = "parent-base"

[[nodes]]
id = "n1"
title = "Step 1"
kind = "task"
executor = "shell"
"#;
        let doc = parse_toml_document(src).unwrap();
        match doc {
            WorkflowTomlDocument::Full(ir) => {
                assert_eq!(ir.extends.as_deref(), Some("parent-base"));
                assert_eq!(ir.nodes.len(), 1);
                assert_eq!(ir.nodes[0].id, "n1");
            }
            WorkflowTomlDocument::Delta(_) => panic!("含非空 [[nodes]] 的文档不应退化为 Delta"),
        }
    }
}

/// 链式解析的父蓝图来源：源 TOML（Delta/Full 皆可）或已解析 IR（二选一非空）。
pub struct ParentWorkflowSource {
    pub source_toml: String,
    pub resolved_ir: Option<WorkflowIr>,
}

/// 链式解析错误（调用方映射为各自错误类型）。
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum ChainResolveError {
    #[error("TOML 解析失败: {0}")]
    Parse(String),
    #[error("缺失父蓝图 `{0}`")]
    ParentMissing(String),
    #[error("检测到工作流循环继承: {0}")]
    Cycle(String),
    #[error("工作流继承合并失败: {0}")]
    Merge(String),
}

/// 链解析推进器的单步结果。
pub enum ChainStep {
    /// 链已解析完成，携带 `(IR, 顶层 extends)`。
    Done(Box<WorkflowIr>, Option<String>),
    /// 需要该 key 的父蓝图（缺失即 `ChainResolveError::ParentMissing`）。
    NeedParent(String),
}

/// `extends` 链解析推进器：循环检测、逐层回溯与合并的唯一实现。
///
/// 调用方以「推进 + 按需补父蓝图」的 async 循环驱动（领域层保持无运行时依赖）：
/// 每轮 `advance` 返回 `NeedParent(key)` 时查库并塞入 `parents`，再推进。
pub struct ChainResolver {
    cur_toml: String,
    deltas: Vec<flow_protocol::WorkflowDeltaSpec>,
    seen: std::collections::BTreeSet<String>,
    /// 已发起父查询、等待调用方补给的键（恢复推进时跳过环检测）。
    awaiting: Option<String>,
    top_extends: Option<String>,
    cur_doc: Option<WorkflowTomlDocument>,
}

impl ChainResolver {
    /// 从根文档构建推进器。
    pub fn new(root_toml: &str) -> Result<Self, ChainResolveError> {
        let cur_doc = Some(
            parse_toml_document(root_toml).map_err(|e| ChainResolveError::Parse(e.to_string()))?,
        );
        Ok(Self {
            cur_toml: root_toml.to_string(),
            deltas: Vec::new(),
            seen: std::collections::BTreeSet::new(),
            awaiting: None,
            top_extends: None,
            cur_doc,
        })
    }

    /// 用已知父蓝图集合推进一步。
    pub fn advance(
        &mut self,
        parents: &std::collections::BTreeMap<String, ParentWorkflowSource>,
    ) -> Result<ChainStep, ChainResolveError> {
        loop {
            let Some(doc) = self.cur_doc.take() else {
                return Ok(ChainStep::NeedParent(String::new()));
            };
            match doc {
                WorkflowTomlDocument::Full(full) => {
                    return Ok(ChainStep::Done(Box::new(full), self.top_extends.clone()));
                }
                WorkflowTomlDocument::Delta(delta) => {
                    let key = delta.extends.clone();
                    if self.awaiting.as_deref() == Some(key.as_str()) {
                        // 恢复推进：该键的父查询已发起过，不算环。
                        self.awaiting = None;
                    } else {
                        if !self.seen.insert(key.clone()) {
                            return Err(ChainResolveError::Cycle(key));
                        }
                        if self.top_extends.is_none() {
                            self.top_extends = Some(key.clone());
                        }
                    }
                    let Some(parent) = parents.get(&key) else {
                        self.cur_doc = Some(WorkflowTomlDocument::Delta(delta));
                        self.awaiting = Some(key.clone());
                        return Ok(ChainStep::NeedParent(key));
                    };
                    self.deltas.push(delta);
                    if !parent.source_toml.trim().is_empty() {
                        self.cur_toml = parent.source_toml.clone();
                        self.cur_doc = Some(
                            parse_toml_document(&parent.source_toml)
                                .map_err(|e| ChainResolveError::Parse(e.to_string()))?,
                        );
                        continue;
                    }
                    let ir = parent
                        .resolved_ir
                        .clone()
                        .ok_or(ChainResolveError::ParentMissing(key))?;
                    return Ok(ChainStep::Done(Box::new(ir), self.top_extends.clone()));
                }
            }
        }
    }

    /// 终态收尾：按回溯顺序合并全部 delta（`Done` 之后调用）。
    pub fn finish(
        self,
        base: WorkflowIr,
    ) -> Result<(WorkflowIr, Option<String>), ChainResolveError> {
        let mut base = base;
        for delta in self.deltas.into_iter().rev() {
            base = crate::merge_workflow_inheritance(&base, &delta)
                .map_err(|e| ChainResolveError::Merge(e.to_string()))?;
        }
        Ok((base, self.top_extends))
    }
}

#[cfg(test)]
mod chain_tests {
    use super::*;
    use flow_protocol::WorkflowIr;
    use std::collections::BTreeMap;

    fn full_ir(key: &str, name: &str) -> WorkflowIr {
        serde_json::from_value(serde_json::json!({
            "schema_version": "v1", "key": key, "name": name, "description": "",
            "nodes": [], "edges": [], "finally_nodes": []
        }))
        .unwrap()
    }

    fn delta_ir(key: &str, parent: &str, name: &str) -> WorkflowIr {
        let mut ir = full_ir(key, name);
        ir.extends = Some(parent.to_string());
        ir
    }

    fn full_toml(key: &str, name: &str) -> String {
        to_toml_pretty(&full_ir(key, name)).unwrap()
    }

    fn delta_toml(key: &str, parent: &str, name: &str) -> String {
        to_toml_pretty(&delta_ir(key, parent, name)).unwrap()
    }

    /// 驱动推进器：模拟调用方的「按需查库」循环。
    fn drive(
        root: &str,
        mut lookup: impl FnMut(&str) -> Option<ParentWorkflowSource>,
    ) -> Result<(WorkflowIr, Option<String>), ChainResolveError> {
        let mut res = ChainResolver::new(root)?;
        let mut parents = BTreeMap::new();
        loop {
            match res.advance(&parents)? {
                ChainStep::Done(ir, _) => return res.finish(*ir),
                ChainStep::NeedParent(k) => {
                    let src =
                        lookup(&k).ok_or_else(|| ChainResolveError::ParentMissing(k.clone()))?;
                    parents.insert(k, src);
                }
            }
        }
    }

    #[test]
    fn full_document_short_circuits_without_lookup() {
        let mut called = false;
        let (ir, ext) = drive(&full_toml("a", "A"), |_| {
            called = true;
            None
        })
        .unwrap();
        assert!(!called);
        assert_eq!(ir.key, "a");
        assert_eq!(ext, None);
    }

    #[test]
    fn delta_chain_walks_and_merges_in_reverse() {
        // 子 delta 改名；父是 Full。合并后应以子名覆盖父名。
        let child = delta_toml("child", "base", "子名");
        let (ir, ext) = drive(&child, |k| {
            assert_eq!(k, "base");
            Some(ParentWorkflowSource {
                source_toml: full_toml("base", "父名"),
                resolved_ir: None,
            })
        })
        .unwrap();
        assert_eq!(ext.as_deref(), Some("base"));
        assert_eq!(ir.name, "子名");
        assert_eq!(ir.key, "child");
    }

    #[test]
    fn cycle_detection_reports_the_repeated_key() {
        let child = delta_toml("child", "base", "子");
        let err = drive(&child, |_| {
            Some(ParentWorkflowSource {
                source_toml: delta_toml("base", "child", "父"),
                resolved_ir: None,
            })
        })
        .unwrap_err();
        assert_eq!(err, ChainResolveError::Cycle("child".to_string()));
    }

    #[test]
    fn missing_parent_is_reported() {
        let child = delta_toml("child", "ghost", "子");
        let err = drive(&child, |_| None).unwrap_err();
        assert_eq!(err, ChainResolveError::ParentMissing("ghost".to_string()));
    }

    #[test]
    fn resolved_ir_parent_fallback_without_source_toml() {
        let child = delta_toml("child", "base", "子名");
        let (ir, _) = drive(&child, |_| {
            Some(ParentWorkflowSource {
                source_toml: String::new(),
                resolved_ir: Some(full_ir("base", "父名")),
            })
        })
        .unwrap();
        assert_eq!(ir.name, "子名");
        assert_eq!(ir.key, "child");
    }
}
