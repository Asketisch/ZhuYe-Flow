//! 可移植工作流包（`.ifpkg`）与迭代节点策略契约（含 SHA-256 完整性校验）。

use chrono::{DateTime, Utc};
use flow_protocol::WorkflowIr;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::toml_codec::{resolve_and_validate_toml, to_toml_pretty};

/// 当前 `.ifpkg` 包结构版本。
pub const IFPKG_SCHEMA_VERSION: u32 = 1;

/// 迭代/映射执行策略（用于声明式批量节点限流与失败语义）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IterationPolicy {
    #[serde(default = "default_max_items")]
    pub max_items: usize,
    #[serde(default = "default_max_concurrency")]
    pub max_concurrency: usize,
    #[serde(default)]
    pub continue_on_error: bool,
}

fn default_max_items() -> usize {
    100
}

fn default_max_concurrency() -> usize {
    4
}

impl Default for IterationPolicy {
    fn default() -> Self {
        Self {
            max_items: default_max_items(),
            max_concurrency: default_max_concurrency(),
            continue_on_error: false,
        }
    }
}

impl IterationPolicy {
    /// 校验迭代策略边界，防止零并发或无界扇出打爆执行面。
    pub fn validate(&self) -> Result<(), String> {
        if self.max_items == 0 || self.max_items > 10_000 {
            return Err("iteration.max_items 必须在 1..=10000 之间".to_string());
        }
        if self.max_concurrency == 0 || self.max_concurrency > 64 {
            return Err("iteration.max_concurrency 必须在 1..=64 之间".to_string());
        }
        Ok(())
    }
}

/// `.ifpkg` 包清单元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPackageManifest {
    pub schema_version: u32,
    #[serde(default = "default_format_version")]
    pub format_version: u32,
    #[serde(default)]
    pub min_app_version: Option<String>,
    pub workflow_key: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    /// `canonical_toml` UTF-8 字节的 SHA-256 小写十六进制摘要。
    pub sha256: String,
}

fn default_format_version() -> u32 {
    IFPKG_SCHEMA_VERSION
}

/// 暂存导入预览中标记的待重绑环境引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageLinkRequirement {
    pub kind: String,
    pub key: String,
    pub node_id: Option<String>,
    pub needs_link: bool,
}

/// 暂存导入预览结果（供确认前人工审阅权限、节点清单与待重绑资源）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPackageStageReport {
    pub manifest: WorkflowPackageManifest,
    pub node_count: usize,
    pub node_ids: Vec<String>,
    pub needs_link: Vec<PackageLinkRequirement>,
    pub has_shell_or_http: bool,
    pub schedules_paused_by_default: bool,
}

/// 自包含可移植工作流包（JSON 序列化后后缀通常为 `.ifpkg.json` 或 `.ifpkg`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPackage {
    pub manifest: WorkflowPackageManifest,
    pub canonical_toml: String,
}

/// 计算文本 UTF-8 字节的 SHA-256 小写十六进制摘要。
pub fn sha256_hex_str(content: &str) -> String {
    let digest = Sha256::digest(content.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// 将已校验的 `WorkflowIr` 打包为带 SHA-256 摘要的 `.ifpkg`。
pub fn export_workflow_package(ir: &WorkflowIr) -> Result<WorkflowPackage, String> {
    let canonical_toml = to_toml_pretty(ir).map_err(|e| format!("序列化 TOML 失败: {e}"))?;
    let sha256 = sha256_hex_str(&canonical_toml);
    Ok(WorkflowPackage {
        manifest: WorkflowPackageManifest {
            schema_version: IFPKG_SCHEMA_VERSION,
            format_version: IFPKG_SCHEMA_VERSION,
            min_app_version: None,
            workflow_key: ir.key.clone(),
            name: ir.name.clone(),
            created_at: Utc::now(),
            sha256,
        },
        canonical_toml,
    })
}

/// 导出前执行明文密钥扫描：命中任何疑似密钥则直接拒绝导出并逐字段列出（绝不静默脱敏）。
pub fn export_workflow_package_checked(
    ir: &WorkflowIr,
    known_secrets: &[&str],
) -> Result<WorkflowPackage, Vec<crate::sanitize_display::SecretLeakHit>> {
    let leaks = crate::sanitize_display::find_secret_leaks_in_ir(ir, known_secrets);
    if !leaks.is_empty() {
        return Err(leaks);
    }
    export_workflow_package(ir).map_err(|msg| {
        vec![crate::sanitize_display::SecretLeakHit {
            field_path: "package".to_string(),
            rule: msg,
        }]
    })
}

/// 校验 `.ifpkg` 的版本、SHA-256 摘要与工作流图拓扑合法性，返回校验后的 `WorkflowIr`。
pub fn verify_and_unpack_package(pkg: &WorkflowPackage) -> Result<WorkflowIr, String> {
    if pkg.manifest.schema_version > IFPKG_SCHEMA_VERSION
        || pkg.manifest.format_version > IFPKG_SCHEMA_VERSION
    {
        return Err(format!(
            "工作流包版本（schema={}, format={}）高于当前支持版本 {IFPKG_SCHEMA_VERSION}，请升级平台后再导入",
            pkg.manifest.schema_version, pkg.manifest.format_version
        ));
    }
    if pkg.manifest.schema_version != IFPKG_SCHEMA_VERSION {
        return Err(format!(
            "不支持的 .ifpkg schema_version: {}",
            pkg.manifest.schema_version
        ));
    }
    let actual = sha256_hex_str(&pkg.canonical_toml);
    if !crate::security::constant_time_eq(
        actual.as_bytes(),
        pkg.manifest.sha256.trim().to_ascii_lowercase().as_bytes(),
    ) {
        return Err("工作流包 SHA-256 摘要校验失败，文件可能已被篡改".to_string());
    }
    let ir = resolve_and_validate_toml(&pkg.canonical_toml, &mut |_| Ok(None))
        .map_err(|e| format!("工作流包拓扑/模板校验失败: {e}"))?;
    // 二次核对 manifest key 与解析后 IR 声明一致，防止元数据欺骗。
    if !pkg.manifest.workflow_key.is_empty() && pkg.manifest.workflow_key != ir.key {
        return Err(format!(
            "manifest workflow_key `{}` 与 TOML 声明 `{}` 不一致",
            pkg.manifest.workflow_key, ir.key
        ));
    }
    Ok(ir)
}

/// 对 `.ifpkg` 执行只读暂存预检，返回待重绑资源清单与风险摘要（不写入数据库）。
pub fn stage_workflow_package(pkg: &WorkflowPackage) -> Result<WorkflowPackageStageReport, String> {
    let ir = verify_and_unpack_package(pkg)?;
    let mut needs_link = Vec::new();
    for req in &ir.requirements {
        needs_link.push(PackageLinkRequirement {
            kind: "credential".to_string(),
            key: req.key.clone(),
            node_id: req.node_id.clone(),
            needs_link: true,
        });
    }
    for cred in ir.sandbox.env.secret_refs.values() {
        needs_link.push(PackageLinkRequirement {
            kind: "sandbox_secret".to_string(),
            key: cred.clone(),
            node_id: None,
            needs_link: true,
        });
    }
    let mut has_shell_or_http = false;
    let mut node_ids = Vec::new();
    for node in ir.nodes.iter().chain(ir.finally_nodes.iter()) {
        node_ids.push(node.id.clone());
        match &node.kind {
            flow_protocol::NodeKind::Task { executor }
                if matches!(
                    executor.to_ascii_lowercase().as_str(),
                    "shell" | "bash" | "http" | "http_request"
                ) =>
            {
                has_shell_or_http = true;
            }
            flow_protocol::NodeKind::Agent {
                role_ref: Some(role),
                ..
            } => {
                needs_link.push(PackageLinkRequirement {
                    kind: "role".to_string(),
                    key: role.clone(),
                    node_id: Some(node.id.clone()),
                    needs_link: true,
                });
            }
            _ => {}
        }
    }
    Ok(WorkflowPackageStageReport {
        manifest: pkg.manifest.clone(),
        node_count: node_ids.len(),
        node_ids,
        needs_link,
        has_shell_or_http,
        schedules_paused_by_default: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_package_roundtrip_and_tamper_detection() {
        let sample_toml = r#"
schema_version = "v1"
key = "demo_pkg"
name = "Demo Package"

[[nodes]]
id = "step1"
title = "Step 1"
kind = "join"
"#;
        let ir = resolve_and_validate_toml(sample_toml, &mut |_| Ok(None)).expect("parse toml");
        let pkg = export_workflow_package(&ir).expect("export");
        let unpacked = verify_and_unpack_package(&pkg).expect("verify");
        assert_eq!(unpacked.key, "demo_pkg");

        let mut tampered = pkg;
        tampered.canonical_toml.push_str("\n# tampered\n");
        assert!(verify_and_unpack_package(&tampered).is_err());

        let policy = IterationPolicy::default();
        assert!(policy.validate().is_ok());
        assert!(
            IterationPolicy {
                max_items: 0,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}
