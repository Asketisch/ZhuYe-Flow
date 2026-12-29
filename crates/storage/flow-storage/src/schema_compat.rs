//! 数据库 Schema 兼容性与升级安全模式检查。
//!
//! 当数据库已应用了高于当前二进制认知的迁移版本时，拒绝静默启动或无限崩溃重启，
//! 转而输出结构化状态供控制面进入只读安全模式（`safe_mode`）并明确提示升级。

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::migrations::MIGRATIONS;
use crate::{PgStorage, StorageError};

/// 运行时数据库与当前二进制的 Schema 兼容评估结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaCompatReport {
    /// 数据库中已存在但当前二进制不识别的更高迁移版本列表。
    pub unknown_future_versions: Vec<String>,
    /// 当前二进制内置但数据库尚未执行的迁移版本列表。
    pub pending_migrations: Vec<String>,
    /// 已应用迁移总数。
    pub applied_count: usize,
    /// 当前二进制支持的最新迁移版本名。
    pub expected_latest_version: String,
    /// 是否需要进入只读安全模式（存在未知未来版本）。
    pub safe_mode_required: bool,
}

/// 纯函数：比对已应用迁移集合与当前二进制内置迁移清单。
pub fn evaluate_schema_compat(
    applied_versions: &[String],
    known_versions: &[&str],
) -> SchemaCompatReport {
    let known_set: BTreeSet<&str> = known_versions.iter().copied().collect();
    let applied_set: BTreeSet<&str> = applied_versions.iter().map(String::as_str).collect();
    let unknown_future_versions: Vec<String> = applied_versions
        .iter()
        .filter(|v| !known_set.contains(v.as_str()))
        .cloned()
        .collect();
    let pending_migrations: Vec<String> = known_versions
        .iter()
        .filter(|v| !applied_set.contains(**v))
        .map(|v| (*v).to_string())
        .collect();
    let expected_latest_version = known_versions
        .last()
        .map(|v| (*v).to_string())
        .unwrap_or_default();
    let safe_mode_required = !unknown_future_versions.is_empty();
    SchemaCompatReport {
        unknown_future_versions,
        pending_migrations,
        applied_count: applied_versions.len(),
        expected_latest_version,
        safe_mode_required,
    }
}

impl PgStorage {
    /// 只读探测数据库 `_schema_migrations` 兼容性（不修改表结构）。
    pub async fn check_schema_compat(&self) -> Result<SchemaCompatReport, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let exists = client
            .query_opt(
                "SELECT 1 FROM information_schema.tables WHERE table_schema = 'public' AND table_name = '_schema_migrations'",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .is_some();
        let known: Vec<&str> = MIGRATIONS.iter().map(|(v, _)| *v).collect();
        if !exists {
            return Ok(evaluate_schema_compat(&[], &known));
        }
        let rows = client
            .query(
                "SELECT version FROM _schema_migrations ORDER BY version ASC",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let applied: Vec<String> = rows.iter().map(|r| r.get("version")).collect();
        Ok(evaluate_schema_compat(&applied, &known))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_future_schema_and_pending_migrations() {
        let known = ["001_a", "002_b", "003_c"];
        let exact =
            evaluate_schema_compat(&["001_a".into(), "002_b".into(), "003_c".into()], &known);
        assert!(!exact.safe_mode_required);
        assert!(exact.pending_migrations.is_empty());

        let behind = evaluate_schema_compat(&["001_a".into()], &known);
        assert!(!behind.safe_mode_required);
        assert_eq!(behind.pending_migrations, vec!["002_b", "003_c"]);

        let ahead = evaluate_schema_compat(
            &[
                "001_a".into(),
                "002_b".into(),
                "003_c".into(),
                "099_future".into(),
            ],
            &known,
        );
        assert!(ahead.safe_mode_required);
        assert_eq!(ahead.unknown_future_versions, vec!["099_future"]);
    }
}
