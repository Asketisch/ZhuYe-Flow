#![deny(warnings)]
//! 显式资产种子导入：加载内置 Role 与通用 SOP 蓝图入库（绝不在启动路径隐式执行）。

use std::path::Path;

use flow_domain::{parse_toml_document, resolve_and_validate_toml};
use flow_protocol::{AgentRoleSpec, RuleSpec, WorkflowIr};
use flow_storage::PgStorage;

/// 将 `templates/roles/*.toml`、`templates/rules/*.toml` 与 `templates/sops/*.toml` 幂等写入全局目录。
pub async fn seed_templates_dir(
    storage: &PgStorage,
    templates_dir: &Path,
) -> Result<(usize, usize), Box<dyn std::error::Error + Send + Sync>> {
    let mut role_count = 0usize;
    let roles_dir = templates_dir.join("roles");
    if roles_dir.exists() {
        let mut entries: Vec<_> = std::fs::read_dir(&roles_dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("toml"))
            .collect();
        entries.sort();
        for path in entries {
            let src = std::fs::read_to_string(&path)?;
            let role: AgentRoleSpec = toml::from_str(&src)?;
            storage.catalog().upsert_role(None, &role, true).await?;
            role_count += 1;
        }
    }

    let rules_dir = templates_dir.join("rules");
    if rules_dir.exists() {
        let mut entries: Vec<_> = std::fs::read_dir(&rules_dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("toml"))
            .collect();
        entries.sort();
        for path in entries {
            let src = std::fs::read_to_string(&path)?;
            let rule: RuleSpec = toml::from_str(&src)?;
            storage.catalog().upsert_rule(None, &rule, true).await?;
        }
    }

    let mut sop_count = 0usize;
    let sops_dir = templates_dir.join("sops");
    if sops_dir.exists() {
        let mut entries: Vec<_> = std::fs::read_dir(&sops_dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("toml"))
            .collect();
        entries.sort();
        for path in entries {
            let src = std::fs::read_to_string(&path)?;
            let ir: WorkflowIr = resolve_and_validate_toml(&src, &mut |parent_key| {
                let candidate = sops_dir.join(format!("{parent_key}.toml"));
                if !candidate.exists() {
                    return Ok(None);
                }
                let p_src = std::fs::read_to_string(&candidate).map_err(|e| e.to_string())?;
                parse_toml_document(&p_src)
                    .map(Some)
                    .map_err(|e| e.to_string())
            })?;
            let ext = ir.extends.clone();
            storage
                .workflows()
                .upsert_workflow(None, true, ext.as_deref(), &src, &ir, None, true)
                .await?;
            sop_count += 1;
        }
    }

    Ok((role_count, sop_count))
}
